//! Puts the files together: what each name written in one is defined by, with
//! enough of the types to follow `a.b().c` to the right `c`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::model::*;
use crate::{Index, others, outside};

/// A definition, by its file and its place there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Gd {
    pub file: u32,
    pub def: DefId,
}

/// What the type parameters in reach stand for: by file and name, and with
/// no name, `Self`.
pub type Env = Rc<Vec<((u32, Sym), Ty)>>;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Unknown,
    Def {
        d: Gd,
        args: Rc<[Ty]>,
    },
    /// A type from outside the checkout, by its last name.
    Out {
        name: Rc<str>,
        args: Rc<[Ty]>,
    },
    Tuple(Rc<[Ty]>),
    Fn {
        params: Rc<[Ty]>,
        ret: Rc<Ty>,
    },
    Param(Gd),
    Bounds(Rc<[Ty]>),
    /// A closure, where it's written.
    Closure {
        file: u32,
        expr: ExprId,
    },
}

impl Ty {
    pub fn out(name: &str, args: Vec<Ty>) -> Ty {
        Ty::Out {
            name: name.into(),
            args: args.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Val {
    Unknown,
    Module(u32, ScopeId),
    /// Something outside the checkout, by its last name, and the type it's a
    /// part of.
    Outside(Rc<str>, Option<Ty>),
    Type(Ty),
    Variant(Gd, Ty),
    Of(Ty),
    Func(Gd, Env),
}

/// The most calls to look through for what goes in a list.
const FILLED: usize = 8;

/// Where a name is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Space {
    Value,
    Type,
    Macro,
    Any,
}

impl Space {
    fn holds(self, kind: Kind) -> bool {
        match self {
            Space::Any => true,
            Space::Macro => kind == Kind::Macro,
            Space::Type => kind.is_type() || kind == Kind::Variant,
            Space::Value => !matches!(
                kind,
                Kind::Macro | Kind::Module | Kind::Interface | Kind::Alias | Kind::TypeParam | Kind::Enum
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Found {
    /// It isn't known what it is.
    Unknown,
    Outside(Rc<str>, Option<Ty>),
    Def(Gd, Env),
    /// The module itself, as `crate` and `self` are.
    Module(u32, ScopeId),
}

/// What's said of a name: where it's defined, or why that isn't known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    pub to: Vec<Gd>,
    /// Picked by name among members, since the type before it isn't known.
    pub guess: bool,
    /// It comes from outside the checkout.
    pub outside: bool,
}

const DEEPEST: u32 = 48;
const FEW: usize = 6;
/// The steps one name may take. Code that goes round in circles, as two
/// aliases of each other do, takes a few ways at each depth, so depth alone
/// doesn't end it soon. The most a name of rb's or uh's own code takes is
/// about 200.
const STEPS: u32 = 5_000;
/// The steps every name of a file may take together, before each gets few.
const FILE_STEPS: u32 = 4_000_000;
const FEW_STEPS: u32 = 500;

pub struct Resolver<'a> {
    pub index: &'a Index,
    vals: RefCell<HashMap<(u32, ExprId, bool), Val>>,
    depth: Cell<u32>,
    /// What's left of [`STEPS`] for the name being worked out, and of
    /// [`FILE_STEPS`].
    steps: Cell<u32>,
    file_steps: Cell<u32>,
    none: Env,
    /// Globs being looked through, so two modules that share everything with
    /// each other don't go round.
    globs: RefCell<HashSet<(u32, ScopeId, u32, Sym)>>,
}

impl<'a> Resolver<'a> {
    pub fn new(index: &'a Index) -> Resolver<'a> {
        Resolver {
            index,
            vals: RefCell::default(),
            depth: Cell::new(0),
            steps: Cell::new(STEPS),
            file_steps: Cell::new(FILE_STEPS),
            none: Rc::new(Vec::new()),
            globs: RefCell::default(),
        }
    }

    pub fn facts(&self, file: u32) -> &'a Facts {
        &self.index.files[file as usize].facts
    }

    fn def(&self, d: Gd) -> &'a Def {
        &self.facts(d.file).defs[d.def as usize]
    }

    fn deeper<T>(&self, none: T, go: impl FnOnce() -> T) -> T {
        if self.depth.get() >= DEEPEST || self.steps.get() == 0 {
            return none;
        }
        self.steps.set(self.steps.get() - 1);
        self.depth.set(self.depth.get() + 1);
        let out = go();
        self.depth.set(self.depth.get() - 1);
        out
    }

    /// What a written name is defined by.
    pub fn answer(&self, file: u32, written: &Written) -> Answer {
        let left = self.file_steps.get();
        let may = if left == 0 { FEW_STEPS } else { STEPS };
        self.steps.set(may);
        let answer = self.answer_in(file, written);
        self.file_steps.set(left.saturating_sub(may - self.steps.get()));
        answer
    }

    fn answer_in(&self, file: u32, written: &Written) -> Answer {
        let one = |d: Gd| Answer {
            to: vec![d],
            ..Answer::default()
        };
        let (expr, space) = match written.what {
            Use::Def(def) => return one(Gd { file, def }),
            Use::Value(expr) => (expr, Space::Value),
            Use::Type(expr) => (expr, Space::Type),
            Use::Macro(expr) => (expr, Space::Macro),
            Use::Either(expr) => (expr, Space::Any),
            Use::Argument { of, name } => {
                let name = self.facts(file).str(name);
                let of_func = |d: Gd| {
                    let Bind::Func(at) = self.def(d).bind else { return None };
                    let facts = self.facts(d.file);
                    let mut names = facts.fns[at as usize].names.iter();
                    let def = *names.find(|&&n| facts.str(facts.defs[n as usize].name) == name)?;
                    Some(Gd { file: d.file, def })
                };
                let known = match self.eval(file, of, Space::Value) {
                    Val::Func(d, _) => of_func(d),
                    Val::Type(ty) => {
                        let made = self.member(&ty, "__init__").and_then(|(d, _)| of_func(d));
                        made.or_else(|| self.member(&ty, name).map(|(d, _)| d))
                    }
                    Val::Outside(..) => {
                        return Answer {
                            outside: true,
                            ..Answer::default()
                        };
                    }
                    _ => None,
                };
                return known.map_or_else(Answer::default, one);
            }
            Use::Key { path, name, own } => {
                let of = self.type_of(file, path);
                let name = self.facts(file).str(name);
                if let Some(answer) = self.among(&of, name) {
                    return answer;
                }
                return match self.member(&of, name) {
                    Some((d, _)) => one(d),
                    None if own != NONE => one(Gd { file, def: own }),
                    None if self.is_outside(&of) => Answer {
                        outside: true,
                        ..Answer::default()
                    },
                    None => Answer::default(),
                };
            }
            Use::Field { path, name } => {
                let name = self.facts(file).str(name);
                let of = match self.eval(file, path, Space::Type) {
                    Val::Type(ty) => self.member(&ty, name),
                    Val::Variant(d, _) => self.own_member(d, name).map(|d| (d, self.none.clone())),
                    Val::Outside(..) => {
                        return Answer {
                            outside: true,
                            ..Answer::default()
                        };
                    }
                    _ => None,
                };
                return match of {
                    Some((d, _)) => one(d),
                    None => self.guess(file, name, true),
                };
            }
        };
        let mut found = self.find(file, expr, space);
        if matches!(found, Found::Unknown | Found::Outside(..)) && space != Space::Any && space != Space::Macro {
            let other = if space == Space::Type {
                Space::Value
            } else {
                Space::Type
            };
            let again = self.find(file, expr, other);
            if matches!(again, Found::Def(..) | Found::Module(..)) {
                found = again;
            }
        }
        if matches!(found, Found::Def(..))
            && let Expr::Member { of, name, .. } = self.facts(file).exprs[expr as usize]
            && let Val::Of(of) = self.eval(file, of, Space::Value)
            && let Some(answer) = self.among(&of, self.facts(file).str(name))
        {
            return answer;
        }
        if let Found::Def(d, _) = found
            && let Some(answer) = self.by_argument(file, expr, d)
        {
            return answer;
        }
        match found {
            Found::Def(d, _) => Answer {
                to: self.builds(d),
                ..Answer::default()
            },
            Found::Module(file, scope) => one(self.module_def(file, scope).unwrap_or(Gd { file, def: NONE })),
            Found::Outside(..) => Answer {
                outside: true,
                ..Answer::default()
            },
            Found::Unknown => {
                let facts = self.facts(file);
                match &facts.exprs[expr as usize] {
                    Expr::Member { name, path: false, .. } => self.guess(file, facts.str(*name), false),
                    _ => Answer::default(),
                }
            }
        }
    }

    /// Which `from` of several `Shape::from(row)` means: `impl From<Row> for
    /// Shape`'s, by what it's given. There can also be ones that aren't here,
    /// as `String` has.
    fn by_argument(&self, file: u32, expr: ExprId, d: Gd) -> Option<Answer> {
        let facts = self.facts(file);
        let &Expr::Member {
            of, name, path: true, ..
        } = facts.exprs.get(expr as usize)?
        else {
            return None;
        };
        if self.lang(file) != Lang::Rust || self.def(d).kind != Kind::Function {
            return None;
        }
        let Val::Type(ty) = self.eval(file, of, Space::Type) else {
            return None;
        };
        let (impls, ours) = match &ty {
            Ty::Def { d, .. } => (self.index.impls.get(d)?, true),
            Ty::Out { name, .. } => (self.index.outside.get(&**name)?, false),
            _ => return None,
        };
        let name = facts.str(name);
        // Each one's function, and what its trait takes.
        let mut all: Vec<(Gd, Ty)> = Vec::new();
        for &(file, at) in impls {
            let facts = self.facts(file);
            let this = &facts.impls[at as usize];
            let Some(own) = facts.known(name).and_then(|n| this.members.get(&n)) else {
                continue;
            };
            let own = Gd { file, def: own[0] };
            let given = match facts.tys.get(this.of_trait as usize) {
                Some(TyExpr::Path { args, .. }) if this.of_trait != NONE => args.first(),
                _ => None,
            };
            match given {
                Some(&given) => all.push((own, self.ty(file, given, &self.none))),
                None if own == d => return None,
                None => {}
            }
        }
        if !all.iter().any(|(own, _)| *own == d) {
            return None;
        }
        let given = match facts.called.get(&expr).map(|&c| &facts.exprs[c as usize]) {
            Some(Expr::Call { args, .. }) => args.first().map_or(Ty::Unknown, |&a| self.type_of(file, a)),
            _ => Ty::Unknown,
        };
        let known = |ty: &Ty| matches!(ty, Ty::Def { .. } | Ty::Out { .. });
        let same = |ty: &Ty| match (ty, &given) {
            (Ty::Def { d: a, .. }, Ty::Def { d: b, .. }) => a == b,
            (Ty::Out { name: a, .. }, Ty::Out { name: b, .. }) => a == b,
            _ => false,
        };
        if known(&given) {
            if let Some((own, _)) = all.iter().find(|(_, ty)| same(ty)) {
                return Some(Answer {
                    to: vec![*own],
                    ..Answer::default()
                });
            }
            all.retain(|(_, ty)| !known(ty));
        }
        if !ours || all.is_empty() {
            return Some(Answer {
                outside: true,
                ..Answer::default()
            });
        }
        (all.len() > 1).then(|| Answer {
            guess: all.len() <= FEW,
            to: if all.len() <= FEW {
                all.into_iter().map(|a| a.0).collect()
            } else {
                Vec::new()
            },
            ..Answer::default()
        })
    }

    /// The functions a name runs or hands on. See [`crate::Name::runs`].
    pub fn runs(&self, file: u32, written: &Written, answer: &Answer) -> Vec<Gd> {
        if answer.guess || matches!(written.what, Use::Def(_)) {
            return Vec::new();
        }
        let made = |d: Gd| {
            let Use::Value(expr) = written.what else { return None };
            if !self.facts(file).called.contains_key(&expr) {
                return None;
            }
            // Its own, or the one it has from what it extends.
            let ty = Ty::Def { d, args: Rc::new([]) };
            let mut made = ["constructor", "__init__"].iter().filter_map(|n| self.member(&ty, n));
            made.next().map(|(d, _)| d)
        };
        answer
            .to
            .iter()
            .filter(|d| d.def != NONE)
            .filter_map(|&d| match self.def(d).kind {
                Kind::Function | Kind::Macro => Some(d),
                Kind::Class => made(d),
                _ => None,
            })
            .map(|d| self.index.stands_for(d))
            .collect()
    }

    /// A Go name can be defined once for each system it's built for, in files
    /// of their own: `open_unix.go`, `open_windows.go`.
    fn builds(&self, d: Gd) -> Vec<Gd> {
        let def = self.def(d);
        let mut all = vec![d];
        if self.lang(d.file) == Lang::Go && def.scope == 0 && self.facts(d.file).by_name.contains_key(&(0, def.name)) {
            let name = self.facts(d.file).str(def.name);
            for file in self.index.beside(d.file) {
                let Some(sym) = self.facts(file).known(name) else {
                    continue;
                };
                if let Found::Def(other, _) = self.own(file, sym, Space::Any) {
                    all.push(other);
                }
            }
        }
        all
    }

    /// The `mod x` a module is declared by.
    fn module_def(&self, file: u32, scope: ScopeId) -> Option<Gd> {
        if scope == 0 {
            return self.index.files[file as usize].declared;
        }
        let facts = self.facts(file);
        let def = facts.defs.iter().position(|d| d.bind == Bind::Scope(scope))?;
        Some(Gd { file, def: def as u32 })
    }

    /// The few members with this name, when the type it's of isn't known.
    fn guess(&self, file: u32, name: &str, field: bool) -> Answer {
        let lang = self.lang(file);
        let mut all = self.index.members.get(name).cloned().unwrap_or_default();
        all.retain(|d| self.lang(d.file) == lang);
        if lang != Lang::Rust && !all.is_empty() {
            // `{ left, right }` isn't a type anyone would look for.
            all.retain(|&d| !self.is_loose(d));
            if all.is_empty() {
                return Answer::default();
            }
        }
        if all.is_empty() {
            return Answer {
                outside: true,
                ..Answer::default()
            };
        }
        if !field && (outside::is_common(name) || lang != Lang::Rust && others::is_common(name)) {
            return Answer::default();
        }
        let to: Vec<Gd> = all
            .into_iter()
            .filter(|&d| !field || self.def(d).kind == Kind::Field)
            .collect();
        let few = (1..=FEW).contains(&to.len());
        Answer {
            to: if few { to } else { Vec::new() },
            guess: few,
            outside: false,
        }
    }

    /// A member of a union: each part has its own, `check.message` of
    /// `Min | Max`.
    fn among(&self, ty: &Ty, name: &str) -> Option<Answer> {
        let Ty::Bounds(all) = ty else { return None };
        let mut to: Vec<Gd> = Vec::new();
        for part in all.iter() {
            if let Some((d, _)) = self.member(part, name)
                && !to.contains(&d)
            {
                to.push(d);
            }
        }
        (to.len() > 1).then(|| Answer {
            to,
            ..Answer::default()
        })
    }

    fn is_nameless(&self, d: Gd) -> bool {
        self.facts(d.file).str(self.def(d).name).is_empty()
    }

    /// Whether a member is only a value's own: `{ left: 1 }`.
    fn is_loose(&self, d: Gd) -> bool {
        let facts = self.facts(d.file);
        match facts.scopes[self.def(d).scope as usize].kind {
            ScopeKind::Class(id) => self.is_nameless(Gd {
                file: d.file,
                def: facts.types[id as usize].def,
            }),
            _ => false,
        }
    }

    // Names.

    /// The definition a name or a path is, without what it stands for.
    pub fn find(&self, file: u32, expr: ExprId, space: Space) -> Found {
        self.deeper(Found::Unknown, || self.find_in(file, expr, space))
    }

    fn find_in(&self, file: u32, expr: ExprId, space: Space) -> Found {
        let facts = self.facts(file);
        let Some(what) = facts.exprs.get(expr as usize) else {
            return Found::Unknown;
        };
        let at = facts.places[expr as usize];
        match what {
            Expr::Name(name) => self.name(file, at, *name, space),
            Expr::Crate => Found::Module(self.index.files[file as usize].root, 0),
            Expr::Up(n) => {
                let mut module = self.module_of(file, at.scope);
                for _ in 0..*n {
                    match self.above(module) {
                        Some(up) => module = up,
                        None => return Found::Unknown,
                    }
                }
                Found::Module(module.0, module.1)
            }
            Expr::With { of, .. } => self.find(file, *of, space),
            Expr::File(spec) => match self.index.locate(file, facts.str(*spec)) {
                // `module.exports = Cursor`: the class, not its file.
                Some(file) => match self.facts(file).exports.map(|e| self.find(file, e, Space::Value)) {
                    Some(Found::Def(d, env)) if matches!(self.def(d).kind, Kind::Class | Kind::Function) => {
                        Found::Def(d, env)
                    }
                    Some(_) => match self.facts(file).exports.map(|e| self.type_of(file, e)) {
                        // `module.exports = class Cursor {}`.
                        Some(Ty::Def { d, .. }) if self.def(d).kind == Kind::Class && !self.is_nameless(d) => {
                            Found::Def(d, self.none.clone())
                        }
                        _ => Found::Module(file, 0),
                    },
                    None => Found::Module(file, 0),
                },
                None => Found::Outside(facts.str(*spec).into(), None),
            },
            Expr::Member { of, name, path, called } => {
                let base = self.eval(file, *of, if *path { Space::Type } else { Space::Value });
                let name = facts.str(*name);
                match base {
                    Val::Module(of, scope) => match self.in_module((of, scope), name, space) {
                        Found::Unknown => self.beyond(of, name),
                        found => found,
                    },
                    Val::Outside(of, _) => Found::Outside(name.into(), Some(Ty::out(&of, Vec::new()))),
                    Val::Type(ty) | Val::Of(ty) => {
                        match self.member_as(&ty, name, *called || *path && self.lang(file) == Lang::Rust) {
                            Some((d, env)) => Found::Def(d, env),
                            None if self.is_outside(&ty) => Found::Outside(name.into(), Some(ty)),
                            None if self.lang(file) == Lang::Rust && outside::is_derived(name) => {
                                Found::Outside(name.into(), Some(ty))
                            }
                            None => Found::Unknown,
                        }
                    }
                    Val::Variant(d, ty) => match self.own_member(d, name) {
                        Some(d) => Found::Def(d, self.none.clone()),
                        None => match self.member(&ty, name) {
                            Some((d, env)) => Found::Def(d, env),
                            None => Found::Unknown,
                        },
                    },
                    Val::Func(..) | Val::Unknown => Found::Unknown,
                }
            }
            // `super(…)`: the class this one extends.
            Expr::Super => match self.type_of(file, expr) {
                Ty::Bounds(all) => match all.iter().find(|t| matches!(t, Ty::Def { .. })) {
                    Some(Ty::Def { d, .. }) => Found::Def(*d, self.none.clone()),
                    _ if !all.is_empty() => Found::Outside("super".into(), Some(Ty::Bounds(all))),
                    _ => Found::Unknown,
                },
                _ => Found::Unknown,
            },
            _ => Found::Unknown,
        }
    }

    fn lang(&self, file: u32) -> Lang {
        self.index.files[file as usize].lang
    }

    /// What a module has that isn't a name in it: a Python package its
    /// modules, and a JavaScript file, itself for who asks for its default.
    fn beyond(&self, module: u32, name: &str) -> Found {
        let found = match self.lang(module) {
            Lang::Python => {
                let path = &self.index.files[module as usize].path;
                (path.ends_with("/__init__.py") || path.ends_with("/__init__.pyi"))
                    .then(|| self.index.locate(module, &format!(".{name}")))
                    .flatten()
            }
            Lang::Web if name == "default" => Some(module),
            Lang::Web => {
                // `module.exports = { name() {} }`.
                let Some(exports) = self.facts(module).exports else {
                    return Found::Unknown;
                };
                return match self.member(&self.type_of(module, exports), name) {
                    Some((d, env)) => Found::Def(d, env),
                    None => Found::Unknown,
                };
            }
            _ => None,
        };
        found.map_or(Found::Unknown, |file| Found::Module(file, 0))
    }

    /// Whether what a type doesn't have here, it may have outside.
    fn is_outside(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Out { .. } | Ty::Tuple(_) | Ty::Fn { .. } | Ty::Closure { .. } => true,
            Ty::Bounds(all) => all.iter().any(|t| self.is_outside(t)),
            _ => false,
        }
    }

    fn module_of(&self, file: u32, mut scope: ScopeId) -> (u32, ScopeId) {
        let facts = self.facts(file);
        while facts.scopes[scope as usize].kind != ScopeKind::Module {
            scope = facts.scopes[scope as usize].parent;
        }
        (file, scope)
    }

    fn above(&self, module: (u32, ScopeId)) -> Option<(u32, ScopeId)> {
        let (file, scope) = module;
        let parent = self.facts(file).scopes[scope as usize].parent;
        if parent != NONE {
            return Some(self.module_of(file, parent));
        }
        let d = self.index.files[file as usize].declared?;
        Some(self.module_of(d.file, self.def(d).scope))
    }

    /// Looks a name up from where it's written, outwards.
    fn name(&self, file: u32, at: At, name: Sym, space: Space) -> Found {
        let facts = self.facts(file);
        let text = facts.str(name);
        let mut scope = at.scope;
        loop {
            let this = &facts.scopes[scope as usize];
            let shut = matches!(this.kind, ScopeKind::Class(_)) && scope != at.scope && self.lang(file) == Lang::Python;
            if !shut {
                match self.in_scope(file, scope, name, space, at.byte) {
                    Found::Unknown => {}
                    found => return found,
                }
            }
            if this.kind == ScopeKind::Module || this.parent == NONE {
                break;
            }
            scope = this.parent;
        }
        if self.lang(file) != Lang::Rust {
            for other in self.index.beside(file) {
                if let Some(sym) = self.facts(other).known(text)
                    && let found @ (Found::Def(..) | Found::Module(..)) = self.own(other, sym, space)
                {
                    return found;
                }
            }
            if self.lang(file) == Lang::Go {
                // A package isn't always called what its folder is.
                for import in &facts.imports {
                    if let Found::Module(package, _) = self.find(file, import.path, Space::Any)
                        && let of = self.facts(package)
                        && of.package.is_some_and(|p| of.str(p) == text)
                    {
                        return Found::Module(package, 0);
                    }
                }
            }
            return Found::Outside(text.into(), None);
        }
        if space != Space::Macro
            && space != Space::Value
            && let Some(&root) = self.index.crates.get(text)
        {
            return Found::Module(root, 0);
        }
        if space == Space::Macro {
            // `#[macro_use]` and textual order are past what's read here.
            if let Some([d]) = self.index.macros.get(text).map(Vec::as_slice) {
                return Found::Def(*d, self.none.clone());
            }
        }
        if space == Space::Any
            && let Some(&d) = self.index.macros.get(text).and_then(|all| all.first())
        {
            return Found::Def(d, self.none.clone());
        }
        Found::Outside(text.into(), None)
    }

    /// A name a Go file gives the others of its package: not its imports.
    fn own(&self, file: u32, name: Sym, space: Space) -> Found {
        let facts = self.facts(file);
        let all = facts.by_name.get(&(0, name)).map(Vec::as_slice).unwrap_or_default();
        let own = |&&d: &&DefId| !matches!(facts.defs[d as usize].bind, Bind::Import(_));
        all.iter()
            .filter(own)
            .find(|&&d| space.holds(facts.defs[d as usize].kind))
            .or_else(|| all.iter().find(own))
            .map_or(Found::Unknown, |&def| Found::Def(Gd { file, def }, self.none.clone()))
    }

    fn in_scope(&self, file: u32, scope: ScopeId, name: Sym, space: Space, byte: u32) -> Found {
        let facts = self.facts(file);
        let rust = self.lang(file) == Lang::Rust;
        let mut outside = None;
        if let Some(all) = facts.by_name.get(&(scope, name)) {
            // The one last bound above, as `let x = x + 1;` rebinds.
            let mut all: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|&d| facts.defs[d as usize].from <= byte)
                .collect();
            all.sort_by_key(|&d| std::cmp::Reverse(facts.defs[d as usize].from));
            if all.is_empty() && self.lang(file) == Lang::Python {
                // A loop's next time round, or a function called later.
                all.extend(facts.by_name.get(&(scope, name)).into_iter().flatten());
            }
            for &d in &all {
                let def = &facts.defs[d as usize];
                if let Bind::Import(at) = def.bind {
                    match self.imported(file, at, space) {
                        found @ (Found::Def(..) | Found::Module(..)) => return found,
                        Found::Outside(name, ty) => outside = Some(Found::Outside(name, ty)),
                        Found::Unknown => outside = Some(Found::Outside(facts.str(name).into(), None)),
                    }
                } else if space.holds(def.kind) {
                    return Found::Def(Gd { file, def: d }, self.none.clone());
                }
            }
            // Only Rust, and TypeScript for the few names that are both,
            // tells a type's name from a value's.
            if !rust
                && let Some(&def) = all
                    .iter()
                    .find(|&&d| !matches!(facts.defs[d as usize].bind, Bind::Import(_)))
            {
                return Found::Def(Gd { file, def }, self.none.clone());
            }
        }
        for &(at, import) in facts.globs.iter().filter(|(s, _)| *s == scope) {
            if !self.globs.borrow_mut().insert((file, at, import, name)) {
                continue;
            }
            let found = match self.eval(file, facts.imports[import as usize].path, Space::Type) {
                Val::Module(file, scope) => self.in_module((file, scope), facts.str(name), space),
                Val::Type(ty @ Ty::Def { .. }) => match self.member(&ty, facts.str(name)) {
                    Some((d, env)) if self.def(d).kind == Kind::Variant => Found::Def(d, env),
                    _ => Found::Unknown,
                },
                _ => Found::Unknown,
            };
            self.globs.borrow_mut().remove(&(file, at, import, name));
            if matches!(found, Found::Def(..) | Found::Module(..)) {
                return found;
            }
        }
        outside.unwrap_or(Found::Unknown)
    }

    fn imported(&self, file: u32, at: u32, space: Space) -> Found {
        let path = self.facts(file).imports[at as usize].path;
        self.deeper(Found::Unknown, || match &self.facts(file).exprs[path as usize] {
            _ if self.lang(file) != Lang::Rust => self.find(file, path, space),
            // `use serde::Serialize`: `serde` isn't looked for among what
            // this very line brings in.
            Expr::Name(name) => {
                let text = self.facts(file).str(*name);
                match self.index.crates.get(text) {
                    Some(&root) => Found::Module(root, 0),
                    None => Found::Outside(text.into(), None),
                }
            }
            _ => self.find(file, path, space),
        })
    }

    fn in_module(&self, module: (u32, ScopeId), name: &str, space: Space) -> Found {
        self.deeper(Found::Unknown, || {
            let found = match self.facts(module.0).known(name) {
                Some(sym) => self.in_scope(module.0, module.1, sym, space, u32::MAX),
                // Not even written there: only what it shares can have it.
                None => self.shared(module, name, space),
            };
            if !matches!(found, Found::Unknown) || module.1 != 0 {
                return found;
            }
            self.index
                .beside(module.0)
                .filter_map(|f| Some(self.own(f, self.facts(f).known(name)?, space)))
                .find(|f| !matches!(f, Found::Unknown))
                .unwrap_or(Found::Unknown)
        })
    }

    /// A name a module has only by sharing all of another's.
    fn shared(&self, module: (u32, ScopeId), name: &str, space: Space) -> Found {
        let facts = self.facts(module.0);
        for &(at, import) in facts.globs.iter().filter(|(s, _)| *s == module.1) {
            if !self.globs.borrow_mut().insert((module.0, at, import, NONE)) {
                continue;
            }
            let found = match self.eval(module.0, facts.imports[import as usize].path, Space::Type) {
                Val::Module(file, scope) => self.in_module((file, scope), name, space),
                Val::Type(ty @ Ty::Def { .. }) => match self.member(&ty, name) {
                    Some((d, env)) if self.def(d).kind == Kind::Variant => Found::Def(d, env),
                    _ => Found::Unknown,
                },
                _ => Found::Unknown,
            };
            self.globs.borrow_mut().remove(&(module.0, at, import, NONE));
            if matches!(found, Found::Def(..) | Found::Module(..)) {
                return found;
            }
        }
        Found::Unknown
    }

    // Members.

    fn own_member(&self, d: Gd, name: &str) -> Option<Gd> {
        let facts = self.facts(d.file);
        let Bind::Type(id) = self.def(d).bind else { return None };
        let of = facts.types[id as usize].members.get(&facts.known(name)?)?;
        of.first().map(|&def| Gd { file: d.file, def })
    }

    /// A type's member of a name, and what its type parameters stand for.
    pub fn member(&self, ty: &Ty, name: &str) -> Option<(Gd, Env)> {
        self.deeper(None, || self.member_in(ty, name, false))
    }

    /// [`Self::member`], a method before a field when it's `called`: the two
    /// can share a name.
    fn member_as(&self, ty: &Ty, name: &str, called: bool) -> Option<(Gd, Env)> {
        if called
            && let Some((d, env)) = self.deeper(None, || self.member_in(ty, name, true))
            && self.def(d).kind != Kind::Field
        {
            return Some((d, env));
        }
        self.member(ty, name)
    }

    fn member_in(&self, ty: &Ty, name: &str, called: bool) -> Option<(Gd, Env)> {
        match ty {
            Ty::Def { d, args } => {
                let facts = self.facts(d.file);
                let Bind::Type(id) = self.def(*d).bind else { return None };
                let decl = &facts.types[id as usize];
                let mut env: Vec<((u32, Sym), Ty)> = decl
                    .generics
                    .iter()
                    .zip(args.iter())
                    .map(|(&g, ty)| ((d.file, g), ty.clone()))
                    .collect();
                env.push(((0, NONE), ty.clone()));
                let own = facts.known(name).and_then(|n| decl.members.get(&n));
                if let Some(of) = own.filter(|of| !called || facts.defs[of[0] as usize].kind != Kind::Field) {
                    return of.first().map(|&def| (Gd { file: d.file, def }, Rc::new(env)));
                }
                let env = Rc::new(env);
                if decl.alias != NONE {
                    let ty = self.ty(d.file, decl.alias, &env);
                    if let Some(found) = self.member(&ty, name) {
                        return Some(found);
                    }
                }
                let impls = self.index.impls.get(d).map(Vec::as_slice).unwrap_or_default();
                if let Some(found) = self.in_impls(impls, ty, args, name) {
                    return Some(found);
                }
                for &base in &decl.bases {
                    if let Some(found) = self.member(&self.ty(d.file, base, &env), name) {
                        return Some(found);
                    }
                }
                if let Some(&def) = facts.known(name).and_then(|n| decl.given.get(&n)?.first()) {
                    return Some((Gd { file: d.file, def }, env));
                }
                self.derefs(impls, ty, args, name)
            }
            Ty::Out { name: of, args } => {
                if let Some(impls) = self.index.outside.get(&**of)
                    && let Some(found) = self.in_impls(impls, ty, args, name)
                {
                    return Some(found);
                }
                if outside::is_pointer(of) {
                    return args.first().and_then(|t| self.member_as(t, name, called));
                }
                self.blanket(ty, name)
            }
            Ty::Param(d) => {
                let Bind::Bounds(bounds) = self.def(*d).bind else {
                    return None;
                };
                let bounds = self.ty(d.file, bounds, &self.none);
                self.member(&bounds, name).map(|(d, env)| (d, self.as_self(env, ty)))
            }
            Ty::Bounds(all) => all.iter().find_map(|t| self.member_as(t, name, called)),
            _ => None,
        }
    }

    fn as_self(&self, env: Env, ty: &Ty) -> Env {
        let mut env: Vec<_> = env.iter().filter(|(k, _)| k.1 != NONE).cloned().collect();
        env.push(((0, NONE), ty.clone()));
        Rc::new(env)
    }

    fn in_impls(&self, impls: &[(u32, u32)], ty: &Ty, args: &[Ty], name: &str) -> Option<(Gd, Env)> {
        let of = |&(file, at): &(u32, u32)| {
            let facts = self.facts(file);
            let this = &facts.impls[at as usize];
            let def = *this.members.get(&facts.known(name)?)?.first()?;
            Some((Gd { file, def }, self.impl_env(file, this, ty, args)))
        };
        let inherent = |&&(file, at): &&(u32, u32)| self.facts(file).impls[at as usize].of_trait == NONE;
        impls
            .iter()
            .filter(inherent)
            .find_map(of)
            .or_else(|| impls.iter().filter(|i| !inherent(i)).find_map(of))
            .or_else(|| {
                // What a trait gives those who don't write their own.
                impls.iter().find_map(|&(file, at)| {
                    let this = &self.facts(file).impls[at as usize];
                    if this.of_trait == NONE {
                        return None;
                    }
                    let env = self.impl_env(file, this, ty, args);
                    let (d, env) = self.member(&self.ty(file, this.of_trait, &env), name)?;
                    Some((d, self.as_self(env, ty)))
                })
            })
    }

    /// `impl<T> Store<T>` for a `Store<Shop>`: `T` is `Shop`.
    fn impl_env(&self, file: u32, this: &Impl, ty: &Ty, args: &[Ty]) -> Env {
        let facts = self.facts(file);
        let mut env = vec![((0, NONE), ty.clone())];
        if let Some(TyExpr::Path { args: named, .. }) = facts.tys.get(this.target as usize) {
            for (&at, ty) in named.iter().zip(args) {
                if let Some(TyExpr::Path { path, .. }) = facts.tys.get(at as usize)
                    && let Expr::Name(name) = facts.exprs[*path as usize]
                    && this.generics.contains(&name)
                {
                    env.push(((file, name), ty.clone()));
                }
            }
        }
        Rc::new(env)
    }

    /// Through a type's own `Deref`.
    fn derefs(&self, impls: &[(u32, u32)], ty: &Ty, args: &[Ty], name: &str) -> Option<(Gd, Env)> {
        if name == "Target" {
            return None;
        }
        for &(file, at) in impls {
            let facts = self.facts(file);
            let this = &facts.impls[at as usize];
            let Some(target) = facts.known("Target").and_then(|n| this.members.get(&n)) else {
                continue;
            };
            let Bind::Type(id) = facts.defs[target[0] as usize].bind else {
                continue;
            };
            let env = self.impl_env(file, this, ty, args);
            let ty = self.ty(file, facts.types[id as usize].alias, &env);
            if let Some(found) = self.member(&ty, name) {
                return Some(found);
            }
        }
        self.blanket(ty, name)
    }

    /// `impl<T> Ext for T`: the only one with this member.
    fn blanket(&self, ty: &Ty, name: &str) -> Option<(Gd, Env)> {
        let mut found = self.index.blanket.iter().filter_map(|&(file, at)| {
            let facts = self.facts(file);
            let this = &facts.impls[at as usize];
            if let Some(def) = facts.known(name).and_then(|n| this.members.get(&n)?.first()) {
                return Some(Gd { file, def: *def });
            }
            self.member(&self.ty(file, this.of_trait, &self.none), name)
                .map(|(d, _)| d)
        });
        let first = found.next()?;
        found
            .next()
            .is_none()
            .then(|| (first, Rc::new(vec![((0, NONE), ty.clone())])))
    }

    // Types.

    /// What an `impl` is of.
    pub fn impl_target(&self, file: u32, this: &Impl) -> Ty {
        let facts = self.facts(file);
        let ty = match facts.tys.get(this.target as usize) {
            Some(TyExpr::Any(parts)) if parts.len() == 1 => parts[0],
            _ => this.target,
        };
        if let Some(TyExpr::Path { path, .. }) = facts.tys.get(ty as usize)
            && let Found::Def(d, _) = self.find(file, *path, Space::Type)
        {
            return match self.def(d).kind {
                Kind::TypeParam => Ty::Param(d),
                _ => Ty::Def { d, args: Rc::new([]) },
            };
        }
        self.ty(file, ty, &self.none)
    }

    pub fn ty(&self, file: u32, ty: TyId, env: &Env) -> Ty {
        self.deeper(Ty::Unknown, || self.ty_in(file, ty, env))
    }

    fn ty_in(&self, file: u32, ty: TyId, env: &Env) -> Ty {
        let facts = self.facts(file);
        let all = |tys: &[TyId]| tys.iter().map(|&t| self.ty(file, t, env)).collect::<Vec<Ty>>();
        match facts.tys.get(ty as usize) {
            None | Some(TyExpr::Unknown) => Ty::Unknown,
            Some(&TyExpr::Own(def)) => Ty::Def {
                d: Gd { file, def },
                args: Rc::new([]),
            },
            Some(TyExpr::Named(name, args)) => Ty::Out {
                name: facts.str(*name).into(),
                args: all(args).into(),
            },
            Some(&TyExpr::Of(expr)) => self.type_of(file, expr),
            Some(TyExpr::Path { path, args }) => {
                let what = &facts.exprs[*path as usize];
                if let Expr::Name(name) = what
                    && let Some((_, ty)) = env.iter().find(|(k, _)| *k == (file, *name))
                {
                    return ty.clone();
                }
                if *what == Expr::SelfType
                    && let Some((_, ty)) = env.iter().find(|(k, _)| k.1 == NONE)
                {
                    return ty.clone();
                }
                let args = all(args);
                match self.eval_with(file, *path, Space::Type, env) {
                    Val::Type(Ty::Def { d, args: had }) => {
                        let given = if args.is_empty() { had } else { args.into() };
                        self.unalias(d, given)
                    }
                    Val::Type(Ty::Out { name, args: had }) => Ty::Out {
                        name,
                        args: if args.is_empty() { had } else { args.into() },
                    },
                    Val::Type(ty) => ty,
                    Val::Of(ty) => ty,
                    Val::Outside(name, _) => Ty::Out {
                        name,
                        args: args.into(),
                    },
                    _ => Ty::Unknown,
                }
            }
            Some(TyExpr::Tuple(parts)) => Ty::Tuple(all(parts).into()),
            Some(TyExpr::List(of)) => Ty::out("Vec", vec![self.ty(file, *of, env)]),
            Some(TyExpr::Fn { params, ret }) => Ty::Fn {
                params: all(params).into(),
                ret: Rc::new(self.ty(file, *ret, env)),
            },
            Some(TyExpr::Bounds(parts)) => {
                let mut parts = all(parts);
                match parts.len() {
                    1 => parts.remove(0),
                    _ => Ty::Bounds(parts.into()),
                }
            }
            Some(TyExpr::Any(parts)) => all(parts)
                .into_iter()
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
        }
    }

    /// `type Reply<T> = Pin<Box<T>>`: what it stands for.
    fn unalias(&self, d: Gd, args: Rc<[Ty]>) -> Ty {
        let facts = self.facts(d.file);
        if let Bind::Type(id) = self.def(d).bind {
            let decl = &facts.types[id as usize];
            if decl.alias != NONE && decl.members.is_empty() && !self.index.impls.contains_key(&d) {
                let env: Vec<_> = decl
                    .generics
                    .iter()
                    .zip(args.iter())
                    .map(|(&g, ty)| ((d.file, g), ty.clone()))
                    .collect();
                let ty = self.ty(d.file, decl.alias, &Rc::new(env));
                if ty != Ty::Unknown {
                    return ty;
                }
            }
        }
        Ty::Def { d, args }
    }

    /// The type a name written in an `impl` or a trait calls `Self`.
    fn self_type(&self, file: u32, mut scope: ScopeId) -> Ty {
        let facts = self.facts(file);
        loop {
            let this = &facts.scopes[scope as usize];
            match this.kind {
                ScopeKind::Impl(at) => return self.ty(file, facts.impls[at as usize].target, &self.none),
                ScopeKind::Trait(id) | ScopeKind::Class(id) => {
                    return Ty::Def {
                        d: Gd {
                            file,
                            def: facts.types[id as usize].def,
                        },
                        args: Rc::new([]),
                    };
                }
                ScopeKind::Module => return Ty::Unknown,
                ScopeKind::Block => {}
            }
            if this.parent == NONE {
                return Ty::Unknown;
            }
            scope = this.parent;
        }
    }

    // Values.

    pub fn eval(&self, file: u32, expr: ExprId, space: Space) -> Val {
        if expr == NONE {
            return Val::Unknown;
        }
        let key = (file, expr, space == Space::Type);
        if let Some(had) = self.vals.borrow().get(&key) {
            return had.clone();
        }
        // While it's worked out, it isn't known: `x = x.next`.
        self.vals.borrow_mut().insert(key, Val::Unknown);
        if self.depth.get() >= DEEPEST {
            self.vals.borrow_mut().remove(&key);
            return Val::Unknown;
        }
        let val = self.eval_with(file, expr, space, &self.none);
        if self.steps.get() == 0 {
            // It was cut short, and another name may get further.
            self.vals.borrow_mut().remove(&key);
        } else {
            self.vals.borrow_mut().insert(key, val.clone());
        }
        val
    }

    /// The type of a value.
    pub fn type_of(&self, file: u32, expr: ExprId) -> Ty {
        match self.eval(file, expr, Space::Value) {
            Val::Of(ty) => ty,
            Val::Variant(_, ty) => ty,
            Val::Type(ty) => ty,
            _ => Ty::Unknown,
        }
    }

    fn eval_with(&self, file: u32, expr: ExprId, space: Space, env: &Env) -> Val {
        self.deeper(Val::Unknown, || self.eval_in(file, expr, space, env))
    }

    fn eval_in(&self, file: u32, expr: ExprId, space: Space, env: &Env) -> Val {
        let facts = self.facts(file);
        let Some(what) = facts.exprs.get(expr as usize) else {
            return Val::Unknown;
        };
        let scope = facts.places[expr as usize].scope;
        match what {
            Expr::Unknown => Val::Unknown,
            Expr::Name(_) | Expr::Member { .. } | Expr::Crate | Expr::Up(_) | Expr::File(_) => {
                let found = match self.find(file, expr, space) {
                    Found::Unknown | Found::Outside(..) if space == Space::Value => {
                        match self.find(file, expr, Space::Type) {
                            found @ (Found::Def(..) | Found::Module(..)) => found,
                            _ => self.find(file, expr, space),
                        }
                    }
                    found => found,
                };
                match found {
                    Found::Def(d, env) => self.of_def(d, &env),
                    Found::Module(file, scope) => Val::Module(file, scope),
                    Found::Outside(name, of) => {
                        // `pair.1`.
                        if let Some(Ty::Tuple(parts)) = &of
                            && let Ok(at) = name.parse::<usize>()
                        {
                            return Val::Of(parts.get(at).cloned().unwrap_or(Ty::Unknown));
                        }
                        if let Some(Ty::Out { name: map, args }) = &of
                            && &**map == "Record"
                        {
                            return Val::Of(args.get(1).cloned().unwrap_or(Ty::Unknown));
                        }
                        if space == Space::Type {
                            let ty = Ty::out(&name, Vec::new());
                            return if outside::is_type(&name) {
                                Val::Type(ty)
                            } else {
                                Val::Outside(name, of)
                            };
                        }
                        // A field or a method's own value isn't known; a call
                        // of one is asked about there.
                        if &*name == "None" {
                            return Val::Of(Ty::out("Option", vec![Ty::Unknown]));
                        }
                        Val::Outside(name, of)
                    }
                    Found::Unknown => Val::Unknown,
                }
            }
            Expr::SelfType => Val::Type(self.self_type(file, scope)),
            Expr::SelfValue => Val::Of(self.self_type(file, scope)),
            Expr::Super => match self.self_type(file, scope) {
                Ty::Def { d, .. } => match self.def(d).bind {
                    Bind::Type(id) => {
                        let bases = &self.facts(d.file).types[id as usize].bases;
                        Val::Of(Ty::Bounds(
                            bases.iter().map(|&b| self.ty(d.file, b, &self.none)).collect(),
                        ))
                    }
                    _ => Val::Unknown,
                },
                _ => Val::Unknown,
            },
            Expr::Await(of) => Val::Of(match self.type_of(file, *of) {
                Ty::Out { name, args } if others::is_promise(&name) => args.first().cloned().unwrap_or(Ty::Unknown),
                ty => ty,
            }),
            Expr::With { of, args } => {
                let args: Vec<Ty> = args.iter().map(|&t| self.ty(file, t, env)).collect();
                match self.eval_with(file, *of, space, env) {
                    Val::Type(Ty::Def { d, .. }) => Val::Type(self.unalias(d, args.into())),
                    Val::Type(Ty::Out { name, .. }) => Val::Type(Ty::Out {
                        name,
                        args: args.into(),
                    }),
                    Val::Func(d, env) => {
                        let mut env = (*env).clone();
                        if let Bind::Func(at) = self.def(d).bind {
                            let func = &self.facts(d.file).fns[at as usize];
                            env.extend(func.generics.iter().zip(args).map(|(&g, ty)| ((d.file, g), ty)));
                        }
                        Val::Func(d, Rc::new(env))
                    }
                    // `collect::<Vec<_>>`.
                    Val::Outside(name, of) => match args.into_iter().next() {
                        Some(ty) => Val::Outside(name, Some(Ty::Tuple(vec![of.unwrap_or(Ty::Unknown), ty].into()))),
                        None => Val::Outside(name, of),
                    },
                    val => val,
                }
            }
            Expr::Call { of, args } => self.call(file, *of, args),
            Expr::Make(path) => match self.eval(file, *path, Space::Type) {
                Val::Type(ty) | Val::Variant(_, ty) => Val::Of(ty),
                Val::Outside(name, _) => Val::Of(Ty::out(&name, Vec::new())),
                _ => Val::Unknown,
            },
            Expr::Lit(lit) => Val::Of(match lit {
                Lit::Str => Ty::out("str", Vec::new()),
                Lit::Number => Ty::out("number", Vec::new()),
                Lit::Bool => Ty::out("bool", Vec::new()),
                Lit::Unit => Ty::Tuple(Rc::new([])),
            }),
            Expr::Try(of) => match self.type_of(file, *of) {
                Ty::Out { args, .. } => Val::Of(args.first().cloned().unwrap_or(Ty::Unknown)),
                _ => Val::Unknown,
            },
            Expr::Index(of) => Val::Of(self.element(&self.type_of(file, *of), true)),
            Expr::Each(of) => Val::Of(self.element(&self.type_of(file, *of), false)),
            Expr::Tuple(parts) => Val::Of(Ty::Tuple(parts.iter().map(|&p| self.type_of(file, p)).collect())),
            Expr::Array(parts) => {
                let first = parts.iter().map(|&p| self.type_of(file, p)).find(|t| *t != Ty::Unknown);
                Val::Of(Ty::out("Vec", vec![first.unwrap_or(Ty::Unknown)]))
            }
            Expr::Closure { .. } => Val::Of(Ty::Closure { file, expr }),
            Expr::Given { closure, at } => self.given(file, *closure, *at),
            Expr::Taken { of, at } => Val::Of(self.taken(file, *of, *at)),
            Expr::Typed(ty) => Val::Of(self.ty(file, *ty, env)).into_type(space),
            Expr::Any(parts) => {
                // `let all: Vec<_> = x.iter().collect()` knows some of it
                // from each side.
                let mut best = Ty::Unknown;
                for &part in parts {
                    let ty = match self.eval_with(file, part, Space::Value, env) {
                        Val::Of(ty) | Val::Variant(_, ty) => ty,
                        Val::Unknown => continue,
                        other if best == Ty::Unknown => return other,
                        _ => continue,
                    };
                    best = fill(best, ty);
                    if is_whole(&best) {
                        break;
                    }
                }
                Val::Of(best)
            }
            Expr::Part { of, at } => match self.type_of(file, *of) {
                Ty::Tuple(parts) => Val::Of(parts.get(*at as usize).cloned().unwrap_or(Ty::Unknown)),
                ty => Val::Of(self.element(&ty, true)),
            },
            Expr::Payload { path, of, at } => match self.eval(file, *path, Space::Value) {
                Val::Variant(d, _) | Val::Type(Ty::Def { d, .. }) => {
                    let args = match self.type_of(file, *of) {
                        Ty::Def { args, .. } => args,
                        ty => match self.through(&ty) {
                            Ty::Def { args, .. } => args,
                            _ => Rc::new([]),
                        },
                    };
                    self.field_type(d, &at.to_string(), &args)
                }
                Val::Outside(name, _) => {
                    let ty = self.through(&self.type_of(file, *of));
                    match (&*name, ty) {
                        ("Some" | "Ok", Ty::Out { args, .. }) => Val::Of(args.first().cloned().unwrap_or(Ty::Unknown)),
                        ("Err", Ty::Out { args, .. }) => Val::Of(args.get(1).cloned().unwrap_or(Ty::Unknown)),
                        _ => Val::Unknown,
                    }
                }
                _ => Val::Unknown,
            },
            Expr::PayloadField { path, name, of } => match self.eval(file, *path, Space::Type) {
                Val::Variant(d, _) | Val::Type(Ty::Def { d, .. }) => {
                    let args = match self.through(&self.type_of(file, *of)) {
                        Ty::Def { args, .. } => args,
                        _ => Rc::new([]),
                    };
                    self.field_type(d, facts.str(*name), &args)
                }
                _ => Val::Unknown,
            },
        }
    }

    fn field_type(&self, d: Gd, name: &str, args: &Rc<[Ty]>) -> Val {
        let Bind::Type(id) = self.def(d).bind else {
            return Val::Unknown;
        };
        let decl = &self.facts(d.file).types[id as usize];
        let env = decl
            .generics
            .iter()
            .zip(args.iter())
            .map(|(&g, ty)| ((d.file, g), ty.clone()))
            .collect();
        match self.own_member(d, name) {
            Some(field) => self.of_def(field, &Rc::new(env)),
            None => Val::Unknown,
        }
    }

    /// What a definition is as a value.
    fn of_def(&self, d: Gd, env: &Env) -> Val {
        let def = self.def(d);
        match def.bind {
            Bind::None => Val::Unknown,
            Bind::Ann(ty) => Val::Of(self.ty(d.file, ty, env)),
            Bind::Init(expr) => match self.eval(d.file, expr, Space::Value) {
                Val::Of(Ty::Out { name, args })
                    if outside::is_filled(&name) && args.iter().all(|t| *t == Ty::Unknown) =>
                {
                    let args = self.put_in(d).unwrap_or(args);
                    Val::Of(Ty::Out { name, args })
                }
                val => val,
            },
            Bind::Func(at) => {
                let func = &self.facts(d.file).fns[at as usize];
                if !func.getter {
                    return Val::Func(d, env.clone());
                }
                Val::Of(self.gives(d.file, func, env))
            }
            Bind::Type(id) => {
                let decl = &self.facts(d.file).types[id as usize];
                if def.kind == Kind::Variant {
                    let of = Gd {
                        file: d.file,
                        def: self.facts(d.file).types[decl.of as usize].def,
                    };
                    let args = self.args_of(of, env);
                    return Val::Variant(d, Ty::Def { d: of, args });
                }
                Val::Type(self.unalias(d, self.args_of(d, env)))
            }
            Bind::Scope(scope) => Val::Module(d.file, scope),
            Bind::File => match self.index.files[d.file as usize].modules.get(&d.def) {
                Some(&file) => Val::Module(file, 0),
                None => Val::Unknown,
            },
            Bind::Import(at) => match self.imported(d.file, at, Space::Any) {
                Found::Def(d, env) => self.of_def(d, &env),
                Found::Module(file, scope) => Val::Module(file, scope),
                Found::Outside(name, of) => Val::Outside(name, of),
                Found::Unknown => Val::Unknown,
            },
            Bind::Bounds(_) => {
                if let Some((_, ty)) = env.iter().find(|(k, _)| *k == (d.file, def.name)) {
                    return Val::Type(ty.clone());
                }
                Val::Type(Ty::Param(d))
            }
        }
    }

    /// What the code puts in a list that starts empty: `let mut rows =
    /// Vec::new(); rows.push(row);`.
    fn put_in(&self, d: Gd) -> Option<Rc<[Ty]>> {
        let facts = self.facts(d.file);
        facts
            .filled
            .get(&self.def(d).name)?
            .iter()
            .take(FILLED)
            .find_map(|&call| {
                let Expr::Call { of, args } = &facts.exprs[call as usize] else {
                    return None;
                };
                let Expr::Member { of: list, .. } = facts.exprs[*of as usize] else {
                    return None;
                };
                if !matches!(self.find(d.file, list, Space::Value), Found::Def(to, _) if to == d) {
                    return None;
                }
                // `insert(at, row)` gives a list and a map the same: what matters
                // is last.
                let types: Vec<Ty> = args.iter().take(2).map(|&a| self.type_of(d.file, a)).collect();
                types.last().is_some_and(|t| *t != Ty::Unknown).then(|| types.into())
            })
    }

    fn args_of(&self, d: Gd, env: &Env) -> Rc<[Ty]> {
        if let Some((_, Ty::Def { d: of, args })) = env.iter().find(|(k, _)| k.1 == NONE)
            && *of == d
        {
            return args.clone();
        }
        Rc::new([])
    }

    fn call(&self, file: u32, of: ExprId, args: &[ExprId]) -> Val {
        let facts = self.facts(file);
        match self.eval(file, of, Space::Value) {
            Val::Func(d, env) => {
                let Bind::Func(at) = self.def(d).bind else {
                    return Val::Unknown;
                };
                let func = &self.facts(d.file).fns[at as usize];
                // What the arguments say of the function's own type
                // parameters: `fn state<T>(read: impl Fn(&State) -> T) -> T`.
                let mut env = (*env).clone();
                for (&param, &arg) in func.params.iter().zip(args) {
                    self.learn(d.file, param, file, arg, &func.generics, &mut env);
                }
                Val::Of(self.gives(d.file, func, &Rc::new(env)))
            }
            Val::Type(ty) => Val::Of(ty),
            Val::Variant(_, ty) => Val::Of(ty),
            Val::Of(ty) => match self.through(&ty) {
                Ty::Fn { ret, .. } => Val::Of((*ret).clone()),
                ty @ Ty::Def { .. } => match self.member(&ty, "()") {
                    Some((d, env)) => match self.def(d).bind {
                        Bind::Func(at) => Val::Of(self.gives(d.file, &self.facts(d.file).fns[at as usize], &env)),
                        _ => Val::Unknown,
                    },
                    None => Val::Unknown,
                },
                ty @ Ty::Closure { .. } => Val::Of(self.returned(&ty)),
                Ty::Bounds(all) => match all.iter().find(|t| matches!(t, Ty::Fn { .. })) {
                    Some(Ty::Fn { ret, .. }) => Val::Of((**ret).clone()),
                    _ => Val::Unknown,
                },
                Ty::Param(d) => match self.bounds(d) {
                    Ty::Fn { ret, .. } => Val::Of((*ret).clone()),
                    _ => Val::Unknown,
                },
                _ => Val::Unknown,
            },
            Val::Outside(name, ty) => {
                let (ty, turbofish) = match ty {
                    Some(Ty::Tuple(parts)) if matches!(facts.exprs[of as usize], Expr::With { .. }) => {
                        (parts.first().cloned(), parts.get(1).cloned())
                    }
                    ty => (ty, None),
                };
                let ty = ty.filter(|t| *t != Ty::Unknown);
                let known = turbofish.is_some();
                let given = match self.lang(file) {
                    Lang::Rust => outside::call(self, file, &name, ty.as_ref(), turbofish, args),
                    lang => others::call(self, lang, file, &name, ty.as_ref(), args),
                };
                if given == Ty::Unknown && !known && !ty.as_ref().is_some_and(|t| self.holds_own(t)) {
                    // Whatever `div()` gives, `.child()` on it is from
                    // outside too.
                    return Val::Of(Ty::out("?", Vec::new()));
                }
                Val::Of(given)
            }
            _ => Val::Unknown,
        }
    }

    /// What a function returns: as it's written, or from what's in it.
    fn gives(&self, file: u32, func: &Func, env: &Env) -> Ty {
        let ty = self.ty(file, func.ret, env);
        if ty != Ty::Unknown {
            return ty;
        }
        func.returns
            .iter()
            .map(|&r| self.type_of(file, r))
            .find(|t| *t != Ty::Unknown)
            .unwrap_or(Ty::Unknown)
    }

    /// Whether a type from outside has one of the checkout's in it, or may.
    fn holds_own(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Out { args, .. } => args.iter().any(|t| self.holds_own(t)),
            Ty::Tuple(parts) | Ty::Bounds(parts) => parts.iter().any(|t| self.holds_own(t)),
            _ => true,
        }
    }

    pub fn bounds(&self, d: Gd) -> Ty {
        match self.def(d).bind {
            Bind::Bounds(ty) => match self.ty(d.file, ty, &self.none) {
                Ty::Bounds(all) => all
                    .iter()
                    .find(|t| matches!(t, Ty::Fn { .. }))
                    .cloned()
                    .unwrap_or(Ty::Bounds(all)),
                ty => ty,
            },
            _ => Ty::Unknown,
        }
    }

    /// Matches what a parameter is declared as with what it's given, for the
    /// type parameters in it.
    fn learn(&self, of: u32, param: TyId, file: u32, arg: ExprId, generics: &[Sym], env: &mut Vec<((u32, Sym), Ty)>) {
        let facts = self.facts(of);
        let is_generic = |ty: TyId| match facts.tys.get(ty as usize) {
            Some(TyExpr::Path { path, .. }) => match facts.exprs[*path as usize] {
                Expr::Name(name) if generics.contains(&name) => Some(name),
                _ => None,
            },
            _ => None,
        };
        let had = |env: &[((u32, Sym), Ty)], name: Sym| env.iter().any(|(k, _)| *k == (of, name));
        match facts.tys.get(param as usize) {
            Some(TyExpr::Fn { ret, .. }) => {
                if let Some(name) = is_generic(*ret).filter(|&n| !had(env, n)) {
                    let ty = self.returned(&self.type_of(file, arg));
                    if ty != Ty::Unknown {
                        env.push(((of, name), ty));
                    }
                }
            }
            Some(&TyExpr::List(inner)) => {
                if let Some(name) = is_generic(inner).filter(|&n| !had(env, n)) {
                    let ty = self.element(&self.type_of(file, arg), false);
                    if ty != Ty::Unknown {
                        env.push(((of, name), ty));
                    }
                }
            }
            Some(TyExpr::Bounds(parts) | TyExpr::Any(parts)) => {
                for &part in parts {
                    self.learn(of, part, file, arg, generics, env);
                }
            }
            Some(TyExpr::Path { args, .. }) => {
                if let Some(name) = is_generic(param) {
                    if had(env, name) {
                        return;
                    }
                    // `F: Fn() -> T` says what `T` is, too.
                    let d = facts.defs.iter().position(|d| {
                        d.name == name
                            && d.kind == Kind::TypeParam
                            && facts
                                .places
                                .get(facts_path(facts, param) as usize)
                                .is_some_and(|p| within(facts, p.scope, d.scope))
                    });
                    if let Some(Bind::Bounds(bounds)) = d.map(|d| facts.defs[d].bind) {
                        self.learn(of, bounds, file, arg, generics, env);
                    }
                    let ty = self.type_of(file, arg);
                    if ty != Ty::Unknown {
                        env.push(((of, name), ty));
                    }
                } else if !args.is_empty() {
                    let given = match self.type_of(file, arg) {
                        Ty::Def { args, .. } | Ty::Out { args, .. } => args,
                        _ => return,
                    };
                    for (&a, ty) in args.iter().zip(given.iter()) {
                        if let Some(name) = is_generic(a).filter(|&n| !had(env, n)) {
                            env.push(((of, name), ty.clone()));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// What calling a function value gives.
    pub fn returned(&self, ty: &Ty) -> Ty {
        match ty {
            Ty::Closure { file, expr } => match &self.facts(*file).exprs[*expr as usize] {
                Expr::Closure { ret, .. } if *ret != NONE => self.ty(*file, *ret, &self.none),
                Expr::Closure { body, .. } => self.type_of(*file, *body),
                _ => Ty::Unknown,
            },
            Ty::Fn { ret, .. } => (**ret).clone(),
            _ => Ty::Unknown,
        }
    }

    /// What a function given as an argument returns: a closure, or one by
    /// name, as in `.map(String::from)` or `.map(Row::new)`.
    pub fn result_of(&self, file: u32, arg: ExprId) -> Ty {
        match self.eval(file, arg, Space::Value) {
            Val::Of(ty) => self.returned(&ty),
            Val::Variant(_, ty) | Val::Type(ty) => ty,
            Val::Func(d, env) => match self.def(d).bind {
                Bind::Func(at) => self.gives(d.file, &self.facts(d.file).fns[at as usize], &env),
                _ => Ty::Unknown,
            },
            Val::Outside(name, ty) if self.lang(file) == Lang::Rust => {
                outside::call(self, file, &name, ty.as_ref(), None, &[])
            }
            _ => Ty::Unknown,
        }
    }

    /// What a function, a class or a function's type takes as parameter `at`.
    fn taken(&self, file: u32, of: ExprId, at: u32) -> Ty {
        let of_func = |d: Gd, env: &Env| match self.def(d).bind {
            Bind::Func(f) => match self.facts(d.file).fns[f as usize].params.get(at as usize) {
                Some(&param) => self.ty(d.file, param, env),
                None => Ty::Unknown,
            },
            _ => Ty::Unknown,
        };
        let of_ty = |ty: &Ty| match ty {
            Ty::Def { .. } => {
                let (d, env) = self.member(ty, "()")?;
                Some(of_func(d, &env))
            }
            Ty::Fn { params, .. } => params.get(at as usize).cloned(),
            Ty::Closure { file, expr } => match &self.facts(*file).exprs[*expr as usize] {
                Expr::Closure { params, .. } => {
                    let param = params.get(at as usize)?;
                    Some(self.ty(*file, *param, &self.none))
                }
                _ => None,
            },
            _ => None,
        };
        match self.eval(file, of, Space::Value) {
            Val::Func(d, env) => of_func(d, &env),
            Val::Type(ty) => match self.member(&ty, "constructor") {
                Some((d, env)) => of_func(d, &env),
                None => Ty::Unknown,
            },
            Val::Of(ty) => match self.through(&ty) {
                Ty::Bounds(all) => all.iter().find_map(of_ty),
                ty => of_ty(&ty),
            }
            .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    /// What a closure's parameter is given by the call it's an argument of.
    fn given(&self, file: u32, closure: ExprId, at: u32) -> Val {
        let facts = self.facts(file);
        let Expr::Closure { call, at: arg, .. } = facts.exprs[closure as usize] else {
            return Val::Unknown;
        };
        if call == NONE {
            return Val::Unknown;
        }
        let Expr::Call { of, args } = &facts.exprs[call as usize] else {
            return Val::Unknown;
        };
        match self.eval(file, *of, Space::Value) {
            Val::Func(d, env) => {
                let Bind::Func(f) = self.def(d).bind else {
                    return Val::Unknown;
                };
                let func = &self.facts(d.file).fns[f as usize];
                let mut env = (*env).clone();
                for (i, (&param, &given)) in func.params.iter().zip(args).enumerate() {
                    if i as u32 != arg {
                        self.learn(d.file, param, file, given, &func.generics, &mut env);
                    }
                }
                let Some(&param) = func.params.get(arg as usize) else {
                    return Val::Unknown;
                };
                let env = Rc::new(env);
                let mut ty = self.through(&self.ty(d.file, param, &env));
                if let Ty::Param(p) = ty {
                    ty = match self.def(p).bind {
                        Bind::Bounds(b) => self.ty(p.file, b, &env),
                        _ => Ty::Unknown,
                    };
                }
                if let Ty::Bounds(all) = &ty {
                    ty = all
                        .iter()
                        .find(|t| matches!(t, Ty::Fn { .. }))
                        .cloned()
                        .unwrap_or(Ty::Unknown);
                }
                match ty {
                    Ty::Fn { params, .. } => Val::Of(params.get(at as usize).cloned().unwrap_or(Ty::Unknown)),
                    _ => Val::Unknown,
                }
            }
            Val::Outside(name, Some(ty)) => {
                let ty = match (&facts.exprs[*of as usize], &ty) {
                    (Expr::With { .. }, Ty::Tuple(parts)) => parts.first().cloned().unwrap_or(Ty::Unknown),
                    _ => ty,
                };
                Val::Of(match self.lang(file) {
                    Lang::Rust => outside::given(self, file, &name, &ty, args, arg, at),
                    _ => others::given(self, file, &name, &ty, args, at),
                })
            }
            _ => Val::Unknown,
        }
    }

    /// A type under `Arc`, `Box` and the like.
    pub fn through(&self, ty: &Ty) -> Ty {
        let mut ty = ty.clone();
        for _ in 0..8 {
            match &ty {
                Ty::Out { name, args } if outside::is_pointer(name) => match args.first() {
                    Some(inner) => ty = inner.clone(),
                    None => return ty,
                },
                _ => return ty,
            }
        }
        ty
    }

    /// What a loop over a type takes out of it, or with `index`, `x[i]`.
    pub fn element(&self, ty: &Ty, index: bool) -> Ty {
        match self.through(ty) {
            Ty::Out { name, args } => {
                if outside::is_map(&name) {
                    return if index {
                        args.get(1).cloned().unwrap_or(Ty::Unknown)
                    } else {
                        Ty::Tuple(args)
                    };
                }
                args.first().cloned().unwrap_or(Ty::Unknown)
            }
            Ty::Bounds(all) => all
                .iter()
                .map(|t| self.element(t, index))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
            Ty::Def { d, args }
                if let Bind::Type(id) = self.def(d).bind
                    && self.lang(d.file) != Lang::Rust
                    && self.facts(d.file).types[id as usize].alias != NONE =>
            {
                // `type Names []string`.
                let decl = &self.facts(d.file).types[id as usize];
                let env = decl
                    .generics
                    .iter()
                    .zip(args.iter())
                    .map(|(&g, t)| ((d.file, g), t.clone()));
                let of = self.ty(d.file, decl.alias, &Rc::new(env.collect()));
                self.deeper(Ty::Unknown, || self.element(&of, index))
            }
            ty @ Ty::Def { .. } => {
                // A type of the checkout's own that's looped over.
                for part in ["Item", "Output"] {
                    if let Some((d, env)) = self.member(&ty, part)
                        && let Val::Type(ty) = self.of_def(d, &env)
                    {
                        return ty;
                    }
                }
                Ty::Unknown
            }
            _ => Ty::Unknown,
        }
    }
}

impl Val {
    fn into_type(self, space: Space) -> Val {
        match self {
            Val::Of(ty) if space == Space::Type => Val::Type(ty),
            val => val,
        }
    }
}

fn facts_path(facts: &Facts, ty: TyId) -> ExprId {
    match facts.tys.get(ty as usize) {
        Some(TyExpr::Path { path, .. }) => *path,
        _ => NONE,
    }
}

fn within(facts: &Facts, mut scope: ScopeId, of: ScopeId) -> bool {
    while scope != NONE {
        if scope == of {
            return true;
        }
        scope = facts.scopes[scope as usize].parent;
    }
    false
}

fn is_whole(ty: &Ty) -> bool {
    match ty {
        Ty::Unknown => false,
        Ty::Out { args, .. } => args.iter().all(is_whole),
        Ty::Tuple(parts) => parts.iter().all(is_whole),
        _ => true,
    }
}

/// What two sides know of one type.
fn fill(one: Ty, other: Ty) -> Ty {
    match (one, other) {
        (Ty::Unknown, other) => other,
        (Ty::Out { name, args }, Ty::Out { args: more, .. }) if !args.is_empty() || !more.is_empty() => {
            let args = if args.is_empty() {
                more
            } else {
                args.iter()
                    .enumerate()
                    .map(|(i, a)| fill(a.clone(), more.get(i).cloned().unwrap_or(Ty::Unknown)))
                    .collect()
            };
            Ty::Out { name, args }
        }
        (Ty::Tuple(parts), Ty::Tuple(more)) => Ty::Tuple(
            parts
                .iter()
                .enumerate()
                .map(|(i, a)| fill(a.clone(), more.get(i).cloned().unwrap_or(Ty::Unknown)))
                .collect(),
        ),
        (one, _) => one,
    }
}
