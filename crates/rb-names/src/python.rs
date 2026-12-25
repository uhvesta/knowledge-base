//! Reads a Python file's names.

use std::collections::HashSet;

use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::read::{Members, Reader, field, fields, first, named};

pub fn read(path: &str, text: &str) -> Facts {
    let mut parser = Parser::new();
    let mut facts = Facts::new(text);
    if parser.set_language(&tree_sitter_python::LANGUAGE.into()).is_err() {
        return facts;
    }
    if let Some(tree) = parser.parse(text, None) {
        let mut python = Python {
            read: Reader::new(text, &mut facts),
            shared: HashSet::new(),
            own: Vec::new(),
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        python.read.testing = path.starts_with("tests/")
            || path.contains("/tests/")
            || name.starts_with("test_")
            || name.ends_with("_test.py");
        python.children(tree.root_node(), 0);
    }
    facts
}

struct Python<'a> {
    read: Reader<'a>,
    /// `global count`, by the function that says it.
    shared: HashSet<(ScopeId, Sym)>,
    /// What each class around this gives itself: `self.x = …`.
    own: Vec<Members>,
}

/// What's said of a function above it.
#[derive(Default)]
struct Marks {
    getter: bool,
    /// It takes the class, or nothing, before its own parameters.
    of_class: bool,
    of_none: bool,
    /// It only says another way to call it.
    overload: bool,
}

impl Python<'_> {
    fn block(&mut self, scope: ScopeId) -> ScopeId {
        self.read.facts.scope(scope, ScopeKind::Block)
    }

    fn children(&mut self, node: Node, scope: ScopeId) {
        for child in named(node) {
            self.statement(child, scope);
        }
    }

    fn statement(&mut self, node: Node, scope: ScopeId) {
        if !self.read.enter() {
            return;
        }
        self.statement_in(node, scope);
        self.read.leave();
    }

    fn statement_in(&mut self, node: Node, scope: ScopeId) {
        match node.kind() {
            "import_statement" => self.imports(node, scope),
            "import_from_statement" => self.imports_from(node, scope),
            "future_import_statement" | "pass_statement" | "break_statement" | "continue_statement" => {}
            "function_definition" => self.function(node, scope, Marks::default()),
            "class_definition" => self.class(node, scope),
            "decorated_definition" => {
                let mut marks = Marks::default();
                for part in named(node) {
                    if part.kind() != "decorator" {
                        continue;
                    }
                    self.children(part, scope);
                    let text = self.read.str(part).trim_start_matches('@').trim();
                    let last = text.split('(').next().unwrap_or(text).rsplit('.').next();
                    match last.unwrap_or(text) {
                        "property" | "cached_property" | "hybrid_property" | "setter" => marks.getter = true,
                        "classmethod" => marks.of_class = true,
                        "staticmethod" => marks.of_none = true,
                        "overload" => marks.overload = true,
                        _ => {}
                    }
                }
                match field(node, "definition") {
                    Some(of) if of.kind() == "function_definition" => self.function(of, scope, marks),
                    Some(of) => self.statement(of, scope),
                    None => {}
                }
            }
            "global_statement" | "nonlocal_statement" => {
                for name in named(node) {
                    let sym = self.read.sym(name);
                    self.shared.insert((scope, sym));
                    self.expr(name, scope);
                }
            }
            "for_statement" => {
                let of = field(node, "right").map_or(NONE, |v| self.expr(v, scope));
                if let Some(left) = field(node, "left") {
                    let each = self.read.at(Expr::Each(of), scope, left);
                    self.bind(left, scope, Bind::Init(each), left.end_byte() as u32);
                }
                for part in ["body", "alternative"] {
                    if let Some(part) = field(node, part) {
                        self.statement(part, scope);
                    }
                }
            }
            "return_statement" => {
                if let Some(value) = first(node) {
                    let given = self.expr(value, scope);
                    if let Some(all) = self.read.returns.last_mut() {
                        all.0.push(given);
                    }
                }
            }
            "except_clause" | "except_group_clause" => {
                let value = field(node, "value").map(|v| (v, self.expr(v, scope)));
                if let (Some((_, of)), Some(name)) = (value, field(node, "alias")) {
                    let made = self.read.at(Expr::Make(of), scope, name);
                    self.bind(name, scope, Bind::Init(made), name.start_byte() as u32);
                }
                for part in named(node) {
                    if Some(part) != value.map(|v| v.0) && Some(part) != field(node, "alias") {
                        self.statement(part, scope);
                    }
                }
            }
            "case_clause" => {
                for part in named(node) {
                    if part.kind() == "case_pattern" {
                        self.case(part, scope);
                    } else {
                        self.statement(part, scope);
                    }
                }
            }
            "type_alias_statement" => {
                let (Some(name), Some(of)) = (field(node, "left"), field(node, "right")) else {
                    return;
                };
                let name = first(name).unwrap_or(name);
                let id = self.read.facts.types.len() as TypeId;
                let def = self.read.define(name, Kind::Alias, scope, 0, Bind::Type(id));
                self.read.declare(def, Vec::new(), Members::new(), Vec::new(), NONE);
                let of = self.ty(of, scope);
                self.read.facts.types[id as usize].alias = of;
            }
            "block"
            | "expression_statement"
            | "if_statement"
            | "elif_clause"
            | "else_clause"
            | "while_statement"
            | "try_statement"
            | "finally_clause"
            | "with_statement"
            | "with_clause"
            | "with_item"
            | "match_statement"
            | "assert_statement"
            | "raise_statement"
            | "delete_statement"
            | "print_statement"
            | "exec_statement"
            | "ERROR" => self.children(node, scope),
            _ => {
                self.expr(node, scope);
            }
        }
    }

    // Imports.

    fn import(&mut self, path: ExprId, name: Sym, node: Node, scope: ScopeId) {
        let at = self.read.facts.imports.len() as u32;
        self.read.facts.imports.push(Import { path, glob: false });
        let from = node.start_byte() as u32;
        let mut def = self.read.def(node, Kind::Import, scope, from, Bind::Import(at));
        def.name = name;
        self.read.facts.define(def);
        self.member_too(scope, name);
    }

    /// `a.b.c`, each part leading to its own module.
    fn dotted(&mut self, node: Node, before: &str) -> ExprId {
        let mut spec = before.to_string();
        let mut last = NONE;
        for part in named(node) {
            if !spec.is_empty() && !spec.ends_with('.') {
                spec.push('.');
            }
            spec.push_str(self.read.str(part));
            let sym = self.read.facts.sym(&spec);
            last = self.read.at(Expr::File(sym), 0, part);
            self.read.write(part, Use::Either(last));
        }
        last
    }

    fn imports(&mut self, node: Node, scope: ScopeId) {
        for part in fields(node, "name") {
            if part.kind() == "aliased_import" {
                let (Some(name), Some(called)) = (field(part, "name"), field(part, "alias")) else {
                    continue;
                };
                let module = self.dotted(name, "");
                let sym = self.read.sym(called);
                self.import(module, sym, called, scope);
                self.read.write(called, Use::Either(module));
                continue;
            }
            self.dotted(part, "");
            // `import a.b` names `a`.
            let Some(first) = first(part) else { continue };
            let sym = self.read.sym(first);
            let module = self.read.at(Expr::File(sym), 0, first);
            self.import(module, sym, first, scope);
        }
    }

    fn imports_from(&mut self, node: Node, scope: ScopeId) {
        let Some(of) = field(node, "module_name") else { return };
        let module = if of.kind() == "relative_import" {
            let dots: String = self.read.str(of).chars().take_while(|c| *c == '.').collect();
            let name = named(of).into_iter().find(|n| n.kind() == "dotted_name");
            match name {
                Some(name) => self.dotted(name, &dots),
                None => {
                    let sym = self.read.facts.sym(&dots);
                    self.read.at(Expr::File(sym), 0, of)
                }
            }
        } else {
            self.dotted(of, "")
        };
        if named(node).iter().any(|n| n.kind() == "wildcard_import") {
            let at = self.read.facts.imports.len() as u32;
            self.read.facts.imports.push(Import {
                path: module,
                glob: true,
            });
            self.read.facts.globs.push((scope, at));
        }
        for part in fields(node, "name") {
            let (name, called) = match part.kind() {
                "aliased_import" => (field(part, "name").unwrap_or(part), field(part, "alias")),
                _ => (part, None),
            };
            let sym = self.read.sym(name);
            let path = self.read.at(
                Expr::Member {
                    of: module,
                    name: sym,
                    path: true,
                    called: false,
                },
                0,
                name,
            );
            self.read.write(name, Use::Either(path));
            if let Some(called) = called {
                self.read.write(called, Use::Either(path));
            }
            let called = called.unwrap_or(name);
            let sym = self.read.sym(called);
            self.import(path, sym, called, scope);
        }
    }

    // Functions and classes.

    /// A name bound straight in a class's body is a member of it.
    fn member_too(&mut self, scope: ScopeId, name: Sym) {
        if let ScopeKind::Class(id) = self.read.facts.scopes[scope as usize].kind
            && let Some(&def) = self.read.facts.by_name.get(&(scope, name)).and_then(|all| all.last())
        {
            self.read.facts.types[id as usize]
                .members
                .entry(name)
                .or_default()
                .push(def);
        }
    }

    fn function(&mut self, node: Node, scope: ScopeId, marks: Marks) {
        let Some(name) = field(node, "name") else { return };
        let in_class = matches!(self.read.facts.scopes[scope as usize].kind, ScopeKind::Class(_));
        let inner = self.block(scope);
        // Named before it's read, as what's in it may use it.
        let at = self.read.facts.fns.len();
        let ret = self.read.untyped();
        let bind = self.read.func(Func {
            ret,
            getter: marks.getter && in_class,
            ..Func::default()
        });
        let def = self
            .read
            .define(name, Kind::Function, scope, name.start_byte() as u32, bind);
        self.read
            .list_as(def, node, if marks.overload { "overload" } else { "" });
        self.read.owners.push(self.read.str(name).to_string());
        let sym = self.read.sym(name);
        self.member_too(scope, sym);
        let own = (in_class && !marks.of_none).then_some(marks.of_class);
        let (params, names) = field(node, "parameters")
            .map(|p| self.params(p, inner, own))
            .unwrap_or_default();
        let ret = field(node, "return_type").map(|t| self.ty(t, scope));
        self.read.returns.push((Vec::new(), None));
        if let Some(body) = field(node, "body") {
            self.statement(body, inner);
        }
        self.read.owners.pop();
        let returns = self.read.returns.pop().unwrap_or_default().0;
        let func = &mut self.read.facts.fns[at];
        func.params = params;
        func.names = names;
        func.returns = returns;
        if let Some(ret) = ret {
            func.ret = ret;
        }
    }

    /// Reads parameters into `scope`: their types without the one for `self`,
    /// and what each is defined as. `own` is whether there's one for `self`,
    /// and it's the class.
    fn params(&mut self, node: Node, scope: ScopeId, own: Option<bool>) -> (Vec<TyId>, Vec<DefId>) {
        let mut own = own;
        let (mut types, mut names) = (Vec::new(), Vec::new());
        for part in named(node) {
            let mut name = match part.kind() {
                "identifier" | "list_splat_pattern" | "dictionary_splat_pattern" | "tuple_pattern" => part,
                "typed_parameter" => match first(part) {
                    Some(name) => name,
                    None => continue,
                },
                "default_parameter" | "typed_default_parameter" => match field(part, "name") {
                    Some(name) => name,
                    None => continue,
                },
                _ => continue,
            };
            let splat = name.kind();
            if matches!(splat, "list_splat_pattern" | "dictionary_splat_pattern") {
                name = first(name).unwrap_or(name);
            }
            let ty = field(part, "type").map(|t| self.ty(t, scope));
            let value = field(part, "value").map(|v| self.expr(v, scope));
            let ty = match (splat, ty) {
                ("list_splat_pattern", ty) => {
                    let of = ty.unwrap_or_else(|| self.read.untyped());
                    Some(self.read.facts.ty(TyExpr::List(of)))
                }
                ("dictionary_splat_pattern", ty) => {
                    let of = ty.unwrap_or_else(|| self.read.untyped());
                    let key = self.known("str", Vec::new());
                    let key = self.read.facts.ty(key);
                    let of = self.known("Map", vec![key, of]);
                    Some(self.read.facts.ty(of))
                }
                (_, ty) => ty,
            };
            if name.kind() == "tuple_pattern" {
                self.bind(name, scope, Bind::None, 0);
                continue;
            }
            let bind = match (own.take(), ty, value) {
                (_, Some(ty), _) => Bind::Ann(ty),
                (Some(class), _, _) => {
                    let this = if class { Expr::SelfType } else { Expr::SelfValue };
                    let this = self.read.at(this, scope, name);
                    self.read.define(name, Kind::Param, scope, 0, Bind::Init(this));
                    continue;
                }
                (_, _, Some(value)) => Bind::Init(value),
                _ => Bind::None,
            };
            names.push(self.read.define(name, Kind::Param, scope, 0, bind));
            types.push(match bind {
                Bind::Ann(ty) => ty,
                Bind::Init(value) => self.read.facts.ty(TyExpr::Of(value)),
                _ => self.read.untyped(),
            });
        }
        (types, names)
    }

    fn class(&mut self, node: Node, scope: ScopeId) {
        let Some(name) = field(node, "name") else { return };
        let id = self.read.facts.types.len() as TypeId;
        let def = self
            .read
            .define(name, Kind::Class, scope, name.start_byte() as u32, Bind::Type(id));
        self.read.declare(def, Vec::new(), Members::new(), Vec::new(), NONE);
        let sym = self.read.sym(name);
        self.member_too(scope, sym);
        let mut bases = Vec::new();
        for part in field(node, "superclasses").map(named).unwrap_or_default() {
            if part.kind() == "keyword_argument" {
                if let Some(value) = field(part, "value") {
                    self.expr(value, scope);
                }
            } else {
                bases.push(self.ty(part, scope));
            }
        }
        self.read.facts.types[id as usize].bases = bases;
        self.read.list(def, node);
        self.read.owners.push(self.read.str(name).to_string());
        let inner = self.read.facts.scope(scope, ScopeKind::Class(id));
        self.own.push(Members::new());
        if let Some(body) = field(node, "body") {
            self.statement(body, inner);
        }
        self.read.owners.pop();
        self.read.facts.types[id as usize].given = self.own.pop().unwrap_or_default();
    }

    // Names given a value.

    /// Binds what's on the left of an assignment, or a loop.
    fn bind(&mut self, node: Node, scope: ScopeId, bind: Bind, from: u32) {
        if !self.read.enter() {
            return;
        }
        match node.kind() {
            "identifier" => {
                let sym = self.read.sym(node);
                if self.shared.contains(&(scope, sym)) {
                    self.expr(node, scope);
                } else {
                    let text = self.read.str(node);
                    let constant = scope == 0 && !text.chars().any(|c| c.is_lowercase());
                    let kind = match self.read.facts.scopes[scope as usize].kind {
                        ScopeKind::Class(_) => Kind::Field,
                        _ if constant => Kind::Const,
                        _ => Kind::Variable,
                    };
                    let new = !self.read.facts.by_name.contains_key(&(scope, sym));
                    let def = self.read.define(node, kind, scope, from, bind);
                    if constant && new && text != "_" {
                        let whole = node.parent().filter(|p| p.kind() == "assignment").unwrap_or(node);
                        self.read.list(def, whole);
                    } else if scope == 0 && new && text.trim_start_matches('_').starts_with(char::is_uppercase) {
                        // `Handler = Callable[[str], None]`: a type, by its name.
                        let whole = node.parent().filter(|p| p.kind() == "assignment").unwrap_or(node);
                        self.read.list_as(def, whole, "alias");
                    }
                    self.member_too(scope, sym);
                }
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list" => {
                for (at, part) in named(node).into_iter().enumerate() {
                    let own = match bind {
                        Bind::Init(of) => Bind::Init(self.read.at(Expr::Part { of, at: at as u32 }, scope, part)),
                        _ => Bind::None,
                    };
                    self.bind(part, scope, own, from);
                }
            }
            "list_splat_pattern" | "as_pattern_target" | "parenthesized_expression" => {
                if let Some(inner) = first(node) {
                    self.bind(inner, scope, bind, from);
                }
            }
            "attribute" => {
                self.expr(node, scope);
                let (Some(of), Some(name)) = (field(node, "object"), field(node, "attribute")) else {
                    self.read.leave();
                    return;
                };
                let sym = self.read.sym(name);
                let new = self.own.last().is_some_and(|own| !own.contains_key(&sym));
                if new && matches!(self.read.str(of), "self" | "cls") {
                    let def = self.read.def(name, Kind::Field, scope, 0, bind);
                    let id = self.read.facts.hold(def);
                    if let Some(own) = self.own.last_mut() {
                        own.insert(sym, vec![id]);
                    }
                }
            }
            _ => {
                self.expr(node, scope);
            }
        }
        self.read.leave();
    }

    /// The names a `case` takes out of what's matched.
    fn case(&mut self, node: Node, scope: ScopeId) {
        if !self.read.enter() {
            return;
        }
        match node.kind() {
            "dotted_name" | "identifier" => {
                let parts = if node.kind() == "identifier" {
                    vec![node]
                } else {
                    named(node)
                };
                if let [name] = parts[..] {
                    self.bind(name, scope, Bind::None, name.start_byte() as u32);
                } else {
                    self.path(&parts, scope);
                }
            }
            "class_pattern" => {
                for (at, part) in named(node).into_iter().enumerate() {
                    if at == 0 && part.kind() == "dotted_name" {
                        self.path(&named(part), scope);
                    } else {
                        self.case(part, scope);
                    }
                }
            }
            "keyword_pattern" => {
                for part in named(node).into_iter().skip(1) {
                    self.case(part, scope);
                }
            }
            "string" | "integer" | "float" | "true" | "false" | "none" => {}
            _ => {
                for part in named(node) {
                    self.case(part, scope);
                }
            }
        }
        self.read.leave();
    }

    /// `a.b.C` written as one.
    fn path(&mut self, parts: &[Node], scope: ScopeId) -> ExprId {
        let mut last = NONE;
        for &part in parts {
            let name = self.read.sym(part);
            let expr = match last {
                NONE => Expr::Name(name),
                of => Expr::Member {
                    of,
                    name,
                    path: false,
                    called: false,
                },
            };
            last = self.read.at(expr, scope, part);
            self.read.write(part, Use::Value(last));
        }
        last
    }

    // Types.

    fn known(&mut self, name: &str, args: Vec<TyId>) -> TyExpr {
        TyExpr::Named(self.read.facts.sym(name), args)
    }

    fn ty(&mut self, node: Node, scope: ScopeId) -> TyId {
        if !self.read.enter() {
            return self.read.untyped();
        }
        let ty = self.ty_in(node, scope);
        self.read.leave();
        ty
    }

    fn ty_in(&mut self, node: Node, scope: ScopeId) -> TyId {
        let what = match node.kind() {
            "type" | "parenthesized_expression" | "type_parameter" => {
                return match first(node) {
                    Some(inner) => self.ty(inner, scope),
                    None => self.read.untyped(),
                };
            }
            "identifier" => {
                let name = self.read.sym(node);
                let path = self.read.at(Expr::Name(name), scope, node);
                self.read.write(node, Use::Type(path));
                match self.read.str(node) {
                    "str" => self.known("str", Vec::new()),
                    "int" | "float" | "bool" => self.known("number", Vec::new()),
                    "list" | "set" | "List" | "Set" => TyExpr::List(self.read.untyped()),
                    "dict" | "Dict" => self.known("Map", Vec::new()),
                    _ => TyExpr::Path { path, args: Vec::new() },
                }
            }
            "attribute" | "member_type" => {
                let path = self.expr(node, scope);
                TyExpr::Path { path, args: Vec::new() }
            }
            "subscript" | "generic_type" => {
                let (of, args) = if node.kind() == "subscript" {
                    (field(node, "value"), fields(node, "subscript"))
                } else {
                    let all = named(node);
                    (all.first().copied(), all.get(1).map(|&a| named(a)).unwrap_or_default())
                };
                let Some(of) = of else { return self.read.untyped() };
                let args = match args[..] {
                    [one] if one.kind() == "tuple" => named(one),
                    _ => args,
                };
                return self.generic(of, &args, scope);
            }
            "binary_operator" | "union_type" => {
                let mut all = Vec::new();
                for part in named(node) {
                    let ty = self.ty(part, scope);
                    if self.read.str(part) != "None" {
                        all.push(ty);
                    }
                }
                match all[..] {
                    [one] => return one,
                    _ => TyExpr::Bounds(all),
                }
            }
            "string" => {
                // `"Shop"`, written before there is a `Shop`.
                let inner = named(node).into_iter().find(|n| n.kind() == "string_content");
                let Some(inner) = inner else { return self.read.untyped() };
                let text = self.read.str(inner);
                if text.is_empty() || !text.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    return self.read.untyped();
                }
                let name = self.read.sym(inner);
                // It's read once the whole file is there.
                let path = self.read.facts.expr(Expr::Name(name), scope, u32::MAX);
                self.read.write(inner, Use::Type(path));
                TyExpr::Path { path, args: Vec::new() }
            }
            "none" | "ellipsis" | "integer" => TyExpr::Unknown,
            "list" => TyExpr::Tuple(named(node).into_iter().map(|t| self.ty(t, scope)).collect()),
            _ => TyExpr::Of(self.expr(node, scope)),
        };
        self.read.facts.ty(what)
    }

    fn generic(&mut self, of: Node, args: &[Node], scope: ScopeId) -> TyId {
        let base = self.ty(of, scope);
        let name = self.read.str(of).rsplit('.').next().unwrap_or_default();
        if name == "Literal" {
            for &arg in args {
                self.expr(arg, scope);
            }
            return self.read.untyped();
        }
        let mut all: Vec<TyId> = args.iter().map(|&a| self.ty(a, scope)).collect();
        let what = match (name, all.as_slice()) {
            (
                "list" | "List" | "Sequence" | "MutableSequence" | "Iterable" | "Iterator" | "set" | "Set"
                | "frozenset" | "FrozenSet" | "AbstractSet" | "deque" | "Deque" | "Collection" | "Generator"
                | "AsyncIterator" | "AsyncIterable" | "AsyncGenerator",
                &[of, ..],
            ) => TyExpr::List(of),
            (
                "dict" | "Dict" | "Mapping" | "MutableMapping" | "defaultdict" | "DefaultDict" | "OrderedDict",
                &[_, _],
            ) => self.known("Map", all),
            ("tuple" | "Tuple", &[of, _]) if self.read.str(args[1]) == "..." => TyExpr::List(of),
            ("tuple" | "Tuple", _) => TyExpr::Tuple(all),
            (
                "Optional" | "Annotated" | "ClassVar" | "Final" | "Type" | "type" | "Required" | "NotRequired",
                &[of, ..],
            ) => {
                return of;
            }
            ("Awaitable" | "Coroutine" | "Task" | "Future", _) => {
                let of = all.pop();
                self.known("Awaitable", of.into_iter().collect())
            }
            ("Union", _) => {
                all.retain(|&t| self.read.facts.tys[t as usize] != TyExpr::Unknown);
                match all[..] {
                    [one] => return one,
                    _ => TyExpr::Bounds(all),
                }
            }
            ("Callable", &[takes, ret]) => {
                let params = match &self.read.facts.tys[takes as usize] {
                    TyExpr::Tuple(all) => all.clone(),
                    _ => Vec::new(),
                };
                TyExpr::Fn { params, ret }
            }
            _ => match &self.read.facts.tys[base as usize] {
                &TyExpr::Path { path, .. } => TyExpr::Path { path, args: all },
                _ => return base,
            },
        };
        self.read.facts.ty(what)
    }

    // Expressions.

    fn expr(&mut self, node: Node, scope: ScopeId) -> ExprId {
        if !self.read.enter() {
            return NONE;
        }
        let expr = self.expr_in(node, scope);
        self.read.leave();
        expr
    }

    fn expr_in(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let what = match node.kind() {
            "identifier" => {
                let name = self.read.sym(node);
                let expr = self.read.at(Expr::Name(name), scope, node);
                self.read.write(node, Use::Value(expr));
                return expr;
            }
            "attribute" | "member_type" => {
                let all = named(node);
                let of = field(node, "object").or_else(|| all.first().copied());
                let name = field(node, "attribute").or_else(|| all.get(1).copied());
                let (Some(of), Some(name)) = (of, name) else {
                    return self.read.unknown(scope, node);
                };
                let of = self.expr(of, scope);
                let called = node
                    .parent()
                    .is_some_and(|p| p.kind() == "call" && field(p, "function") == Some(node));
                let sym = self.read.sym(name);
                let expr = self.read.at(
                    Expr::Member {
                        of,
                        name: sym,
                        path: false,
                        called,
                    },
                    scope,
                    name,
                );
                self.read.write(name, Use::Value(expr));
                return expr;
            }
            "assignment" => {
                let from = node.end_byte() as u32;
                let value = field(node, "right");
                let given = value.map(|v| self.expr(v, scope));
                let ty = field(node, "type").map(|t| self.ty(t, scope));
                let bind = match (ty, given) {
                    (Some(ty), _) => Bind::Ann(ty),
                    (_, Some(given)) => Bind::Init(given),
                    _ => Bind::None,
                };
                // `yaml = None`, for when it isn't there: whatever else it is
                // says more.
                let nothing = value.is_some_and(|v| v.kind() == "none");
                if let Some(left) = field(node, "left") {
                    self.bind(left, scope, bind, if nothing { 0 } else { from });
                }
                return given.unwrap_or(NONE);
            }
            "named_expression" => {
                let given = field(node, "value").map_or(NONE, |v| self.expr(v, scope));
                if let Some(name) = field(node, "name") {
                    self.bind(name, scope, Bind::Init(given), node.end_byte() as u32);
                }
                return given;
            }
            "as_pattern" => {
                let of = first(node).map_or(NONE, |v| self.expr(v, scope));
                if let Some(name) = field(node, "alias") {
                    let failed = node.parent().is_some_and(|p| p.kind().starts_with("except"));
                    let made = if failed {
                        self.read.at(Expr::Make(of), scope, name)
                    } else {
                        // `with open_shop() as shop`: what its `__enter__`
                        // gives, mostly itself.
                        let sym = self.read.facts.sym("__enter__");
                        let enter = Expr::Member {
                            of,
                            name: sym,
                            path: false,
                            called: true,
                        };
                        let enter = self.read.at(enter, scope, name);
                        let call = Expr::Call {
                            of: enter,
                            args: Vec::new(),
                        };
                        let call = self.read.at(call, scope, name);
                        self.read.at(Expr::Any(vec![call, of]), scope, name)
                    };
                    self.bind(name, scope, Bind::Init(made), node.end_byte() as u32);
                }
                return of;
            }
            "call" => return self.call(node, scope),
            "subscript" => {
                let of = field(node, "value").map_or(NONE, |v| self.expr(v, scope));
                let at = fields(node, "subscript");
                let slice = at.iter().any(|n| n.kind() == "slice");
                for part in at {
                    self.expr(part, scope);
                }
                if slice {
                    return of;
                }
                Expr::Index(of)
            }
            "lambda" => {
                let inner = self.block(scope);
                let closure = self.read.unknown(scope, node);
                let mut params = Vec::new();
                for (at, part) in field(node, "parameters")
                    .map(named)
                    .unwrap_or_default()
                    .into_iter()
                    .enumerate()
                {
                    if part.kind() == "identifier" {
                        let given = self.read.at(Expr::Given { closure, at: at as u32 }, inner, part);
                        self.read.define(part, Kind::Param, inner, 0, Bind::Init(given));
                        params.push(self.read.facts.ty(TyExpr::Of(given)));
                    } else if let Some(name) = field(part, "name") {
                        let value = field(part, "value").map_or(NONE, |v| self.expr(v, scope));
                        self.read.define(name, Kind::Param, inner, 0, Bind::Init(value));
                    }
                }
                let body = field(node, "body").map_or(NONE, |b| self.expr(b, inner));
                self.read.facts.exprs[closure as usize] = Expr::Closure {
                    params,
                    ret: NONE,
                    body,
                    call: NONE,
                    at: 0,
                };
                return closure;
            }
            "list_comprehension" | "set_comprehension" | "generator_expression" | "dictionary_comprehension" => {
                let inner = self.block(scope);
                let body = field(node, "body");
                for part in named(node) {
                    if Some(part) == body {
                        continue;
                    }
                    if part.kind() != "for_in_clause" {
                        self.expr(part, inner);
                        continue;
                    }
                    let of = field(part, "right").map_or(NONE, |v| self.expr(v, inner));
                    if let Some(left) = field(part, "left") {
                        let each = self.read.at(Expr::Each(of), inner, left);
                        self.bind(left, inner, Bind::Init(each), 0);
                    }
                }
                let Some(body) = body else {
                    return self.read.unknown(scope, node);
                };
                if body.kind() == "pair" {
                    return self.dictionary(&[body], inner, node);
                }
                let of = self.expr(body, inner);
                Expr::Array(vec![of])
            }
            "dictionary" => return self.dictionary(&named(node), scope, node),
            "list" | "set" => {
                let all = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                Expr::Array(all)
            }
            "tuple" | "expression_list" => {
                let all = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                Expr::Tuple(all)
            }
            "list_splat" => {
                let of = first(node).map_or(NONE, |n| self.expr(n, scope));
                Expr::Each(of)
            }
            "await" => {
                let of = first(node).map_or(NONE, |n| self.expr(n, scope));
                Expr::Await(of)
            }
            "yield" => {
                let of = first(node).map_or(NONE, |n| self.expr(n, scope));
                let each = self.read.at(Expr::Array(vec![of]), scope, node);
                if let Some(all) = self.read.returns.last_mut() {
                    all.0.push(each);
                }
                Expr::Unknown
            }
            "parenthesized_expression" => {
                return first(node).map_or(NONE, |n| self.expr(n, scope));
            }
            "conditional_expression" => {
                let all: Vec<ExprId> = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                match all[..] {
                    [yes, _, no] => Expr::Any(vec![yes, no]),
                    _ => Expr::Unknown,
                }
            }
            "boolean_operator" | "binary_operator" => {
                let all = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                Expr::Any(all)
            }
            "string" | "concatenated_string" => {
                self.children(node, scope);
                Expr::Lit(Lit::Str)
            }
            "string_start" | "string_content" | "string_end" | "type_conversion" | "escape_sequence" => Expr::Unknown,
            "integer" | "float" => Expr::Lit(Lit::Number),
            "true" | "false" => Expr::Lit(Lit::Bool),
            "none" | "ellipsis" => Expr::Unknown,
            "comparison_operator" | "not_operator" => {
                for child in named(node) {
                    self.expr(child, scope);
                }
                Expr::Lit(Lit::Bool)
            }
            "type" => {
                let ty = self.ty(node, scope);
                Expr::Typed(ty)
            }
            _ => {
                for child in named(node) {
                    self.statement(child, scope);
                }
                Expr::Unknown
            }
        };
        self.read.at(what, scope, node)
    }

    fn dictionary(&mut self, parts: &[Node], scope: ScopeId, node: Node) -> ExprId {
        let mut both = (Vec::new(), Vec::new());
        for &part in parts {
            if part.kind() != "pair" {
                self.expr(part, scope);
                continue;
            }
            if let Some(key) = field(part, "key") {
                both.0.push(self.expr(key, scope));
            }
            if let Some(value) = field(part, "value") {
                both.1.push(self.expr(value, scope));
            }
        }
        let mut of = |mut all: Vec<ExprId>| {
            // The first few say as much as a table's thousands.
            all.truncate(4);
            let any = self.read.at(Expr::Any(all), scope, node);
            self.read.facts.ty(TyExpr::Of(any))
        };
        let args = vec![of(both.0), of(both.1)];
        let ty = self.known("Map", args);
        let ty = self.read.facts.ty(ty);
        self.read.at(Expr::Typed(ty), scope, node)
    }

    fn call(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let Some(function) = field(node, "function") else {
            return self.read.unknown(scope, node);
        };
        if self.read.str(function) == "super" {
            self.children(node, scope);
            return self.read.at(Expr::Super, scope, node);
        }
        let of = self.expr(function, scope);
        let mut args = Vec::new();
        let list = field(node, "arguments");
        let parts = match list {
            Some(list) if list.kind() == "argument_list" => named(list),
            Some(one) => vec![one],
            None => Vec::new(),
        };
        for part in parts {
            if part.kind() != "keyword_argument" {
                args.push(self.expr(part, scope));
                continue;
            }
            if let Some(name) = field(part, "name") {
                let sym = self.read.sym(name);
                self.read.write(name, Use::Argument { of, name: sym });
            }
            if let Some(value) = field(part, "value") {
                self.expr(value, scope);
            }
        }
        // `cast(Shop, x)`.
        if let ("cast" | "typing.cast", &[ty, _]) = (self.read.str(function), args.as_slice()) {
            return self.read.at(Expr::Make(ty), scope, node);
        }
        let call = self.read.at(Expr::Call { of, args: args.clone() }, scope, node);
        for (i, arg) in args.into_iter().enumerate() {
            if let Some(Expr::Closure { call: own, at, .. }) = self.read.facts.exprs.get_mut(arg as usize) {
                (*own, *at) = (call, i as u32);
            }
        }
        call
    }
}
