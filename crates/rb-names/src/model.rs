//! What a language's reader says about one file, in terms every language
//! shares: scopes, definitions, expressions, types, and each name written.
//! [`crate::resolve`] puts the files together.

use std::collections::HashMap;

/// A string, by its place in the file's own table.
pub type Sym = u32;
pub type ExprId = u32;
pub type TyId = u32;
pub type DefId = u32;
pub type ScopeId = u32;
pub type TypeId = u32;

pub const NONE: u32 = u32::MAX;

/// A language, with the ones that share files' names and imports as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    /// TypeScript and JavaScript.
    Web,
    Python,
    Go,
}

impl Lang {
    pub fn of(path: &str) -> Option<Lang> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let (_, ext) = name.rsplit_once('.')?;
        match ext {
            "rs" => Some(Lang::Rust),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Lang::Web),
            "py" | "pyi" => Some(Lang::Python),
            "go" => Some(Lang::Go),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Function,
    Struct,
    Class,
    Enum,
    Interface,
    Alias,
    Variant,
    Field,
    Const,
    Module,
    Macro,
    Param,
    Variable,
    TypeParam,
    Import,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Struct => "struct",
            Kind::Class => "class",
            Kind::Enum => "enum",
            Kind::Interface => "interface",
            Kind::Alias => "alias",
            Kind::Variant => "variant",
            Kind::Field => "field",
            Kind::Const => "const",
            Kind::Module => "module",
            Kind::Macro => "macro",
            Kind::Param => "parameter",
            Kind::Variable => "variable",
            Kind::TypeParam => "type parameter",
            Kind::Import => "import",
        }
    }

    /// Found where a type is written.
    pub fn is_type(self) -> bool {
        matches!(
            self,
            Kind::Struct | Kind::Class | Kind::Enum | Kind::Interface | Kind::Alias | Kind::TypeParam | Kind::Module
        )
    }
}

/// How a definition's type is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bind {
    None,
    /// Written: `x: &Symbol`.
    Ann(TyId),
    /// That of an expression: `let x = make()`.
    Init(ExprId),
    /// A function, by its place in [`Facts::fns`].
    Func(u32),
    /// A type, by its place in [`Facts::types`].
    Type(TypeId),
    /// A module whose names are a scope of this file.
    Scope(ScopeId),
    /// A module in a file of its own.
    File,
    /// A name brought in, by its place in [`Facts::imports`].
    Import(u32),
    /// A type parameter: its bounds.
    Bounds(TyId),
}

#[derive(Debug, Clone)]
pub struct Def {
    pub name: Sym,
    pub kind: Kind,
    /// 0-based line and byte column of the name.
    pub line: u32,
    pub col: u32,
    pub scope: ScopeId,
    /// The byte it can be seen from: a `let` isn't there above itself.
    pub from: u32,
    pub bind: Bind,
}

#[derive(Debug, Clone, Default)]
pub struct Func {
    /// Without `self`.
    pub params: Vec<TyId>,
    pub ret: TyId,
    /// The parameters themselves, where a call can give one by name.
    pub names: Vec<DefId>,
    pub generics: Vec<Sym>,
    /// Python and TypeScript often leave a return type out: what it returns.
    pub returns: Vec<ExprId>,
    /// `get x()`, `@property`: read without a call.
    pub getter: bool,
}

#[derive(Debug, Clone)]
pub struct TypeDecl {
    pub def: DefId,
    pub generics: Vec<Sym>,
    pub members: HashMap<Sym, Vec<DefId>>,
    /// Fields only ever given a value: `this.x = 1`, `self.x = 1`. One it
    /// extends may declare them.
    pub given: HashMap<Sym, Vec<DefId>>,
    /// What it extends or, for a trait, asks for.
    pub bases: Vec<TyId>,
    /// `type A = B`, and Go's `type A B`.
    pub alias: TyId,
    /// The enum a variant belongs to.
    pub of: TypeId,
}

/// Members written apart from their type.
#[derive(Debug, Clone)]
pub struct Impl {
    pub target: TyId,
    pub of_trait: TyId,
    pub generics: Vec<Sym>,
    pub members: HashMap<Sym, Vec<DefId>>,
    pub scope: ScopeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    /// A module: its names are its members.
    Module,
    /// An `impl` or trait body, whose `Self` is this.
    Impl(u32),
    Trait(TypeId),
    /// A class body: its names aren't seen from the functions in it.
    Class(TypeId),
    Block,
}

#[derive(Debug, Clone)]
pub struct Scope {
    pub parent: ScopeId,
    pub kind: ScopeKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lit {
    Str,
    Number,
    Bool,
    Unit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Unknown,
    Name(Sym),
    /// `a.b`, or `a::b` with `path`.
    /// `called` when it's what a call calls, so a method rather than a field.
    Member {
        of: ExprId,
        name: Sym,
        path: bool,
        called: bool,
    },
    /// The crate, or the module this many above the one it's in.
    Crate,
    Up(u32),
    /// `Self`, and `self`.
    SelfType,
    SelfValue,
    /// `super`: what the class around it extends.
    Super,
    /// The module an import names, as it's written: `./sync`, `a.b`.
    File(Sym),
    /// `await x`: what a promise is of.
    Await(ExprId),
    Call {
        of: ExprId,
        args: Vec<ExprId>,
    },
    /// `Shop { .. }`.
    Make(ExprId),
    Lit(Lit),
    /// `x?`, `x.await`.
    Try(ExprId),
    Index(ExprId),
    Tuple(Vec<ExprId>),
    Array(Vec<ExprId>),
    /// The type of each parameter where it's written, and what it returns.
    Closure {
        params: Vec<TyId>,
        ret: TyId,
        body: ExprId,
        call: ExprId,
        at: u32,
    },
    /// What a closure's call gives its parameter.
    Given {
        closure: ExprId,
        at: u32,
    },
    /// `foo::<T>`.
    With {
        of: ExprId,
        args: Vec<TyId>,
    },
    Typed(TyId),
    /// The first of these whose type is known.
    Any(Vec<ExprId>),
    /// Each of these, as a loop has them.
    Each(ExprId),
    Part {
        of: ExprId,
        at: u32,
    },
    /// What a function takes as its parameter `at`.
    Taken {
        of: ExprId,
        at: u32,
    },
    /// What a pattern takes out of `of`: `Some(x)`, `Shape::Square(side)`.
    Payload {
        path: ExprId,
        of: ExprId,
        at: u32,
    },
    PayloadField {
        path: ExprId,
        of: ExprId,
        name: Sym,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TyExpr {
    Unknown,
    /// One with no name of its own: `{ id: string }`.
    Own(DefId),
    /// One of the language's own, by the name the resolver knows it by.
    Named(Sym, Vec<TyId>),
    /// Of a value: `typeof api`.
    Of(ExprId),
    Path {
        path: ExprId,
        args: Vec<TyId>,
    },
    Tuple(Vec<TyId>),
    List(TyId),
    Fn {
        params: Vec<TyId>,
        ret: TyId,
    },
    /// `impl A + B`, `dyn A`, `T: A`.
    Bounds(Vec<TyId>),
    /// The first that's known: `string | Shop`.
    Any(Vec<TyId>),
}

#[derive(Debug, Clone)]
pub struct Import {
    /// What it stands for.
    pub path: ExprId,
    pub glob: bool,
}

/// What a name written in the file is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Use {
    /// Where a definition is.
    Def(DefId),
    /// A name, or the last of a path or member access.
    Value(ExprId),
    Type(ExprId),
    Macro(ExprId),
    /// In a `use`: any kind.
    Either(ExprId),
    /// A field named in `path { name: .. }`, or in a pattern.
    Field {
        path: ExprId,
        name: Sym,
    },
    /// `find(name=1)`: a parameter of what's called, or a class's field.
    Argument {
        of: ExprId,
        name: Sym,
    },
    /// The same of a value, `{ name }` or `{ name: 1 }`: what `path` has by
    /// that name, or else the definition it is itself.
    Key {
        path: ExprId,
        name: Sym,
        own: DefId,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Written {
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub what: Use,
}

#[derive(Debug, Clone, Copy)]
pub struct At {
    pub scope: ScopeId,
    pub byte: u32,
}

/// A definition an outline of the file lists: a function, a type or a
/// constant.
#[derive(Debug, Clone)]
pub struct Item {
    pub def: DefId,
    /// Its last line, 0-based.
    pub end: u32,
    /// What it's in, from the outside in: `["Query"]`.
    pub owners: Vec<String>,
    /// In Rust, the trait it's part of an `impl` of.
    pub of: String,
    pub test: bool,
    /// What it's declared as, where its kind doesn't say: "declaration" for
    /// a function with nothing in it, as a trait's or an interface's.
    pub word: &'static str,
}

/// One file, read.
#[derive(Debug, Default)]
pub struct Facts {
    pub strings: Vec<String>,
    by_string: HashMap<String, Sym>,
    pub scopes: Vec<Scope>,
    pub defs: Vec<Def>,
    pub by_name: HashMap<(ScopeId, Sym), Vec<DefId>>,
    pub fns: Vec<Func>,
    pub types: Vec<TypeDecl>,
    pub impls: Vec<Impl>,
    pub imports: Vec<Import>,
    /// The imports of everything in a module, by scope.
    pub globs: Vec<(ScopeId, u32)>,
    pub exprs: Vec<Expr>,
    pub places: Vec<At>,
    pub tys: Vec<TyExpr>,
    pub written: Vec<Written>,
    /// `mod x;`, and the names of the inline modules it's in.
    pub files: Vec<(DefId, Vec<String>, Option<String>)>,
    /// Go's `package`: the files of a folder with the same one share names.
    pub package: Option<Sym>,
    pub items: Vec<Item>,
    /// The function that runs for one of the ways it's declared.
    pub stands_for: HashMap<DefId, DefId>,
    /// The calls that put something in a variable, by its name:
    /// `rows.push(row)`. They say what it's a list of when it starts empty.
    pub filled: HashMap<Sym, Vec<ExprId>>,
    /// What's called, or made with `new`, and by which expression.
    pub called: HashMap<ExprId, ExprId>,
    /// The modules in files of their own that are only for tests.
    pub tests: Vec<DefId>,
    /// `module.exports = …`: what `require` of the file gives.
    pub exports: Option<ExprId>,
    /// Where each line starts.
    pub lines: Vec<u32>,
}

impl Facts {
    pub fn new(text: &str) -> Facts {
        let mut facts = Facts {
            lines: std::iter::once(0)
                .chain(
                    text.bytes()
                        .enumerate()
                        .filter(|(_, b)| *b == b'\n')
                        .map(|(i, _)| i as u32 + 1),
                )
                .collect(),
            ..Facts::default()
        };
        facts.scope(NONE, ScopeKind::Module);
        facts
    }

    pub fn sym(&mut self, text: &str) -> Sym {
        if let Some(&sym) = self.by_string.get(text) {
            return sym;
        }
        let sym = self.strings.len() as Sym;
        self.strings.push(text.into());
        self.by_string.insert(text.into(), sym);
        sym
    }

    pub fn known(&self, text: &str) -> Option<Sym> {
        self.by_string.get(text).copied()
    }

    pub fn str(&self, sym: Sym) -> &str {
        &self.strings[sym as usize]
    }

    pub fn scope(&mut self, parent: ScopeId, kind: ScopeKind) -> ScopeId {
        self.scopes.push(Scope { parent, kind });
        self.scopes.len() as ScopeId - 1
    }

    pub fn place(&self, byte: u32) -> (u32, u32) {
        let line = self.lines.partition_point(|&start| start <= byte) - 1;
        (line as u32, byte - self.lines[line])
    }

    pub fn expr(&mut self, expr: Expr, scope: ScopeId, byte: u32) -> ExprId {
        if let Expr::Call { of, .. } | Expr::Make(of) = expr {
            let call = self.exprs.len() as ExprId;
            if let Some(&Expr::Member { of: list, name, .. }) = self.exprs.get(of as usize)
                && let Some(&Expr::Name(list)) = self.exprs.get(list as usize)
                && matches!(
                    self.str(name),
                    "push" | "push_back" | "push_front" | "insert" | "append" | "add" | "set" | "unshift"
                )
            {
                self.filled.entry(list).or_default().push(call);
            }
            self.called.insert(of, call);
            if let Some(&Expr::With { of, .. }) = self.exprs.get(of as usize) {
                self.called.insert(of, call);
            }
        }
        self.exprs.push(expr);
        self.places.push(At { scope, byte });
        self.exprs.len() as ExprId - 1
    }

    pub fn ty(&mut self, ty: TyExpr) -> TyId {
        self.tys.push(ty);
        self.tys.len() as TyId - 1
    }

    /// Adds a definition that's found by name in its scope.
    pub fn define(&mut self, def: Def) -> DefId {
        let id = self.hold(def);
        let def = &self.defs[id as usize];
        self.by_name.entry((def.scope, def.name)).or_default().push(id);
        id
    }

    /// Adds one that's only a member of something, such as a field.
    pub fn hold(&mut self, def: Def) -> DefId {
        self.defs.push(def);
        self.defs.len() as DefId - 1
    }

    pub fn write(&mut self, byte: u32, len: u32, what: Use) {
        let (line, col) = self.place(byte);
        self.written.push(Written { line, col, len, what });
    }
}
