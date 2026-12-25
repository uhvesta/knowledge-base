//! Reads a TypeScript or JavaScript file's names.

use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::read::{Members, Reader, field, fields, first, named, slots};

pub fn read(path: &str, text: &str) -> Facts {
    let mut parser = Parser::new();
    let mut facts = Facts::new(text);
    // `<T>x` is a cast in TypeScript, and markup everywhere else.
    let language = if path.ends_with("ts") {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT
    } else {
        tree_sitter_typescript::LANGUAGE_TSX
    };
    if parser.set_language(&language.into()).is_err() {
        return facts;
    }
    if let Some(tree) = parser.parse(text, None) {
        let mut web = Web {
            read: Reader::new(text, &mut facts),
            own: Vec::new(),
            this: Vec::new(),
            inside: false,
            passed: false,
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        web.read.testing = [".test.", ".spec."].iter().any(|t| name.contains(t))
            || path
                .split('/')
                .rev()
                .skip(1)
                .any(|p| matches!(p, "__tests__" | "test" | "tests"));
        web.children(tree.root_node(), 0);
    }
    facts
}

struct Web<'a> {
    read: Reader<'a>,
    /// What each class around this gives itself: `this.x = …`.
    own: Vec<Vec<(Sym, DefId)>>,
    /// What each function around this says its `this` is.
    this: Vec<Option<TyId>>,
    /// Whether this is in a function.
    inside: bool,
    /// Whether an object here is a function's own business, as in
    /// `el("a", { onclick: () => go() })`: what's in it isn't listed. One
    /// that the function gives back is.
    passed: bool,
}

/// Whether a function gives back an object written there, `({ add, close })`.
fn gives_object(node: Node) -> bool {
    match node.kind() {
        "object" => true,
        "parenthesized_expression" | "as_expression" | "satisfies_expression" => first(node).is_some_and(gives_object),
        _ => false,
    }
}

/// The type of what's written somewhere, when that place says: a value that's
/// of it, or the type.
type Want = Option<ExprId>;

fn is_function(node: Node) -> bool {
    matches!(
        node.kind(),
        "arrow_function" | "function_expression" | "generator_function"
    )
}

impl Web<'_> {
    fn block(&mut self, scope: ScopeId) -> ScopeId {
        self.read.facts.scope(scope, ScopeKind::Block)
    }

    fn children(&mut self, node: Node, scope: ScopeId) {
        for child in named(node) {
            self.statement(child, scope);
        }
    }

    /// The text of a string, and what's between its quotes.
    fn quoted<'t>(&self, node: Node<'t>) -> (String, Node<'t>) {
        let inner = first(node).unwrap_or(node);
        (self.read.str(node).trim_matches(['"', '\'', '`']).to_string(), inner)
    }

    /// The file a string names, from `import`, `require` or `export … from`.
    fn module(&mut self, node: Node) -> ExprId {
        let (spec, inner) = self.quoted(node);
        let sym = self.read.facts.sym(&spec);
        let module = self.read.at(Expr::File(sym), 0, node);
        self.read.write(inner, Use::Either(module));
        module
    }

    fn of_module(&mut self, module: ExprId, name: Sym, node: Node) -> ExprId {
        self.read.at(
            Expr::Member {
                of: module,
                name,
                path: true,
                called: false,
            },
            0,
            node,
        )
    }

    /// Adds a name for something that's elsewhere.
    fn import(&mut self, path: ExprId, name: Sym, node: Node, scope: ScopeId) {
        let at = self.read.facts.imports.len() as u32;
        self.read.facts.imports.push(Import { path, glob: false });
        let mut def = self.read.def(node, Kind::Import, scope, 0, Bind::Import(at));
        def.name = name;
        self.read.facts.define(def);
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
            "export_statement" => self.export(node, scope),
            "function_declaration" | "generator_function_declaration" | "function_signature" => {
                let Some(name) = field(node, "name") else { return };
                self.read.owners.push(self.read.str(name).to_string());
                let (bind, _) = self.function(node, scope, None);
                self.read.owners.pop();
                let def = self.read.define(name, Kind::Function, scope, 0, bind);
                let said = field(node, "body").is_none();
                self.read.list_as(def, node, if said { "overload" } else { "" });
            }
            "class_declaration" | "abstract_class_declaration" => {
                self.class(node, scope);
            }
            "interface_declaration" => self.interface(node, scope),
            "type_alias_declaration" => self.alias(node, scope),
            "enum_declaration" => self.enumeration(node, scope),
            "internal_module" | "module" => {
                let inner = self.block(scope);
                if let Some(name) = field(node, "name").filter(|n| n.kind() == "identifier") {
                    self.read.define(name, Kind::Module, scope, 0, Bind::Scope(inner));
                }
                if let Some(body) = field(node, "body") {
                    self.children(body, inner);
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let constant = field(node, "kind").is_some_and(|k| k.kind() == "const");
                for part in named(node) {
                    if part.kind() != "variable_declarator" {
                        continue;
                    }
                    let Some(name) = field(part, "name") else { continue };
                    if let Some(value) = field(part, "value")
                        && self.required(name, value, scope)
                    {
                        continue;
                    }
                    let ty = field(part, "type").map(|t| self.annotation(t, scope));
                    let want = ty.map(|ty| self.read.at(Expr::Typed(ty), scope, name));
                    let value = field(part, "value");
                    let named = name.kind() == "identifier"
                        && value.is_some_and(|v| is_function(v) || scope == 0 && v.kind() == "object");
                    if named {
                        self.read.owners.push(self.read.str(name).to_string());
                    }
                    let given = value.map(|v| self.value(v, scope, want));
                    if named {
                        self.read.owners.pop();
                    }
                    let kind = match value {
                        Some(v) if is_function(v) => Kind::Function,
                        _ if constant && scope == 0 => Kind::Const,
                        _ => Kind::Variable,
                    };
                    let value = match (want, given) {
                        (Some(want), _) => want,
                        (_, Some(given)) => given,
                        _ => self.read.unknown(scope, name),
                    };
                    self.pattern(name, scope, value, kind);
                    if name.kind() == "identifier" && matches!(kind, Kind::Function | Kind::Const) {
                        let sym = self.read.sym(name);
                        let all = self.read.facts.by_name.get(&(scope, sym));
                        if let Some(&def) = all.and_then(|all| all.last()) {
                            self.read.list(def, part);
                        }
                    }
                }
            }
            "statement_block" | "switch_body" | "class_static_block" => {
                let inner = self.block(scope);
                self.children(node, inner);
            }
            "for_statement" => {
                let inner = self.block(scope);
                self.children(node, inner);
            }
            "for_in_statement" => {
                let inner = self.block(scope);
                let of = field(node, "right").map_or(NONE, |v| self.expr(v, scope));
                let values = field(node, "operator").is_some_and(|o| o.kind() == "of");
                if let Some(left) = field(node, "left") {
                    if field(node, "kind").is_some() {
                        let each = if values { Expr::Each(of) } else { Expr::Lit(Lit::Str) };
                        let each = self.read.at(each, scope, left);
                        self.pattern(left, inner, each, Kind::Variable);
                    } else {
                        self.expr(left, inner);
                    }
                }
                if let Some(body) = field(node, "body") {
                    self.statement(body, inner);
                }
            }
            "catch_clause" => {
                let inner = self.block(scope);
                if let Some(param) = field(node, "parameter") {
                    let value = self.read.unknown(inner, param);
                    self.pattern(param, inner, value, Kind::Variable);
                }
                if let Some(body) = field(node, "body") {
                    self.children(body, inner);
                }
            }
            "return_statement" => {
                let value = first(node);
                if let Some(value) = value {
                    let want = self.read.returns.last().and_then(|r| r.1);
                    let was = std::mem::replace(&mut self.passed, self.inside && !gives_object(value));
                    let given = self.value(value, scope, want);
                    self.passed = was;
                    if let Some(all) = self.read.returns.last_mut() {
                        all.0.push(given);
                    }
                }
            }
            "labeled_statement" => {
                if let Some(body) = field(node, "body") {
                    self.statement(body, scope);
                }
            }
            "break_statement" | "continue_statement" => {}
            "expression_statement"
            | "if_statement"
            | "else_clause"
            | "while_statement"
            | "do_statement"
            | "try_statement"
            | "finally_clause"
            | "switch_statement"
            | "switch_case"
            | "switch_default"
            | "throw_statement"
            | "ambient_declaration"
            | "ERROR" => self.children(node, scope),
            _ => {
                self.expr(node, scope);
            }
        }
    }

    /// `const sync = require("./sync")`, and `const { run } = …`: imports, as
    /// they'd be written now.
    fn required(&mut self, name: Node, value: Node, scope: ScopeId) -> bool {
        let list = field(value, "arguments").map(named).unwrap_or_default();
        let (Some(function), [file]) = (field(value, "function"), &list[..]) else {
            return false;
        };
        if self.read.str(function) != "require" || file.kind() != "string" {
            return false;
        }
        let parts = match name.kind() {
            "identifier" => Vec::new(),
            "object_pattern" => named(name),
            _ => return false,
        };
        let plain = |part: &Node| {
            part.kind() == "shorthand_property_identifier_pattern"
                || part.kind() == "pair_pattern"
                    && field(*part, "key").is_some_and(|k| k.kind() == "property_identifier")
                    && field(*part, "value").is_some_and(|v| v.kind() == "identifier")
        };
        if !parts.iter().all(plain) {
            return false;
        }
        let module = self.module(*file);
        if name.kind() == "identifier" {
            let sym = self.read.sym(name);
            self.import(module, sym, name, scope);
            self.read.write(name, Use::Either(module));
        }
        for part in parts {
            let (key, called) = match (field(part, "key"), field(part, "value")) {
                (Some(key), Some(value)) => (key, value),
                _ => (part, part),
            };
            let sym = self.read.sym(key);
            let path = self.of_module(module, sym, key);
            self.read.write(key, Use::Either(path));
            if called != key {
                self.read.write(called, Use::Either(path));
            }
            let sym = self.read.sym(called);
            self.import(path, sym, called, scope);
        }
        true
    }

    fn imports(&mut self, node: Node, scope: ScopeId) {
        let source = field(node, "source").or_else(|| {
            named(node)
                .into_iter()
                .find(|n| n.kind() == "import_require_clause")
                .and_then(|n| field(n, "source"))
        });
        let Some(source) = source else { return };
        let module = self.module(source);
        for clause in named(node) {
            if !matches!(clause.kind(), "import_clause" | "import_require_clause") {
                continue;
            }
            for part in named(clause) {
                match part.kind() {
                    "identifier" => {
                        let default = self.read.facts.sym("default");
                        let path = self.of_module(module, default, part);
                        let name = self.read.sym(part);
                        self.import(path, name, part, scope);
                        self.read.write(part, Use::Either(path));
                    }
                    "namespace_import" => {
                        if let Some(name) = first(part) {
                            let sym = self.read.sym(name);
                            self.import(module, sym, name, scope);
                            self.read.write(name, Use::Either(module));
                        }
                    }
                    "named_imports" => {
                        for one in named(part) {
                            let Some(name) = field(one, "name") else { continue };
                            let sym = self.read.sym(name);
                            let path = self.of_module(module, sym, name);
                            self.read.write(name, Use::Either(path));
                            let called = field(one, "alias").unwrap_or(name);
                            if called != name {
                                self.read.write(called, Use::Either(path));
                            }
                            let sym = self.read.sym(called);
                            self.import(path, sym, called, scope);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn export(&mut self, node: Node, scope: ScopeId) {
        let module = field(node, "source").map(|s| self.module(s));
        let default = self.read.facts.sym("default");
        let mut cursor = node.walk();
        let marks: Vec<&str> = node
            .children(&mut cursor)
            .filter(|c| !c.is_named())
            .map(|c| c.kind())
            .collect();
        for part in named(node) {
            match part.kind() {
                "export_clause" => {
                    for one in named(part) {
                        let Some(name) = field(one, "name") else { continue };
                        let sym = self.read.sym(name);
                        let path = match module {
                            Some(module) => {
                                let path = self.of_module(module, sym, name);
                                self.read.write(name, Use::Either(path));
                                path
                            }
                            None => self.expr(name, scope),
                        };
                        let called = field(one, "alias");
                        if let Some(called) = called {
                            self.read.write(called, Use::Either(path));
                        }
                        if module.is_some() || called.is_some() {
                            let called = called.unwrap_or(name);
                            let sym = self.read.sym(called);
                            self.import(path, sym, called, scope);
                        }
                    }
                }
                "namespace_export" => {
                    if let (Some(module), Some(name)) = (module, first(part)) {
                        let sym = self.read.sym(name);
                        self.import(module, sym, name, scope);
                        self.read.write(name, Use::Either(module));
                    }
                }
                "decorator" => self.children(part, scope),
                "string" => {}
                _ => {
                    self.statement(part, scope);
                    if !marks.iter().any(|m| matches!(*m, "default" | "=")) {
                        continue;
                    }
                    // `export default function name() {}`, or of a value.
                    let path = match field(part, "name") {
                        Some(name) => {
                            let sym = self.read.sym(name);
                            self.read.at(Expr::Name(sym), scope, name)
                        }
                        None if part.kind() == "identifier" => {
                            let sym = self.read.sym(part);
                            self.read.at(Expr::Name(sym), scope, part)
                        }
                        None => {
                            let mut def = self.read.def(part, Kind::Const, scope, 0, Bind::None);
                            def.name = default;
                            self.read.facts.define(def);
                            continue;
                        }
                    };
                    self.import(path, default, part, scope);
                }
            }
        }
        if let Some(module) = module.filter(|_| marks.contains(&"*")) {
            let at = self.read.facts.imports.len() as u32;
            self.read.facts.imports.push(Import {
                path: module,
                glob: true,
            });
            self.read.facts.globs.push((scope, at));
        }
    }

    // Functions.

    fn generics(&mut self, node: Node, scope: ScopeId) -> Vec<Sym> {
        let mut all = Vec::new();
        for part in field(node, "type_parameters").map(named).unwrap_or_default() {
            let Some(name) = field(part, "name") else { continue };
            let bounds = match field(part, "constraint").and_then(|c| first(c)) {
                Some(bounds) => self.ty(bounds, scope),
                None => self.read.untyped(),
            };
            if let Some(value) = field(part, "value").and_then(|c| first(c)) {
                self.ty(value, scope);
            }
            self.read.define(name, Kind::TypeParam, scope, 0, Bind::Bounds(bounds));
            all.push(self.read.sym(name));
        }
        all
    }

    /// A function's parameters, into `scope`. `closure` is the function as a
    /// value, and what's wanted of it, for those whose types aren't written.
    fn params(&mut self, node: Node, scope: ScopeId, closure: Option<(ExprId, Want)>) -> Vec<TyId> {
        let list = match field(node, "parameter") {
            Some(one) => vec![one],
            None => field(node, "parameters").map(named).unwrap_or_default(),
        };
        let mut all = Vec::new();
        for part in list {
            if part.kind() == "decorator" {
                self.children(part, scope);
                continue;
            }
            let pattern = field(part, "pattern").unwrap_or(part);
            let at = all.len() as u32;
            let mut ty = match field(part, "type") {
                Some(ty) => self.annotation(ty, scope),
                None => self.read.untyped(),
            };
            let value = field(part, "value").map(|v| self.expr(v, scope));
            if pattern.kind() == "this" {
                if let Some(this) = self.this.last_mut() {
                    *this = Some(ty);
                }
                continue;
            }
            let typed = field(part, "type").is_some();
            let of = match (typed, closure) {
                (true, _) => self.read.at(Expr::Typed(ty), scope, pattern),
                (_, Some((closure, None))) => self.read.at(Expr::Given { closure, at }, scope, pattern),
                (_, Some((_, Some(want)))) => self.read.at(Expr::Taken { of: want, at }, scope, pattern),
                _ => value.unwrap_or_else(|| self.read.unknown(scope, pattern)),
            };
            if !typed {
                ty = self.read.facts.ty(TyExpr::Of(of));
            }
            all.push(ty);
            self.pattern(pattern, scope, of, Kind::Param);
        }
        all
    }

    fn returned(&mut self, node: Node, scope: ScopeId) -> Option<TyId> {
        field(node, "return_type").map(|t| self.annotation(t, scope))
    }

    /// Reads a function: what it is, and what each `return` in it gives.
    fn function(&mut self, node: Node, scope: ScopeId, closure: Option<(ExprId, Want)>) -> (Bind, Vec<ExprId>) {
        let scope = self.block(scope);
        let generics = self.generics(node, scope);
        // An arrow function's `this` is that of what's around it.
        let own = node.kind() != "arrow_function";
        if own {
            self.this.push(None);
        }
        let params = self.params(node, scope, closure);
        let ret = self.returned(node, scope);
        let mut returns = Vec::new();
        let was = (self.inside, self.passed);
        (self.inside, self.passed) = (true, true);
        let mut cursor = node.walk();
        let mut marks = node.children(&mut cursor);
        let waits = marks.any(|c| c.kind() == "async");
        if let Some(body) = field(node, "body") {
            let mut want = match (ret, closure) {
                (Some(ty), _) => Some(self.read.at(Expr::Typed(ty), scope, body)),
                (None, Some((_, Some(want)))) => Some(self.read.at(
                    Expr::Call {
                        of: want,
                        args: Vec::new(),
                    },
                    scope,
                    body,
                )),
                _ => None,
            };
            if waits {
                want = want.map(|want| self.read.at(Expr::Await(want), scope, body));
            }
            if body.kind() == "statement_block" {
                self.read.returns.push((Vec::new(), want));
                self.children(body, scope);
                returns = self.read.returns.pop().unwrap_or_default().0;
            } else {
                self.passed = !gives_object(body);
                returns.push(self.value(body, scope, want));
            }
        }
        (self.inside, self.passed) = was;
        let mut cursor = node.walk();
        let getter = node.children(&mut cursor).any(|c| c.kind() == "get");
        if own {
            self.this.pop();
        }
        let ret = ret.unwrap_or_else(|| self.read.untyped());
        let bind = self.read.func(Func {
            params,
            ret,
            generics,
            returns: returns.clone(),
            getter,
            ..Func::default()
        });
        (bind, returns)
    }

    /// Names what a pattern takes out of `value`.
    fn pattern(&mut self, node: Node, scope: ScopeId, value: ExprId, kind: Kind) {
        if !self.read.enter() {
            return;
        }
        match node.kind() {
            "identifier" => {
                self.read.define(node, kind, scope, 0, Bind::Init(value));
            }
            "object_pattern" => {
                for part in named(node) {
                    let (name, default) = match part.kind() {
                        "object_assignment_pattern" => (field(part, "left").unwrap_or(part), field(part, "right")),
                        _ => (part, None),
                    };
                    if let Some(default) = default {
                        self.expr(default, scope);
                    }
                    match name.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let member = self.member_of(value, name, scope);
                            let def = self.read.def(name, kind, scope, 0, Bind::Init(member));
                            let own = self.read.facts.define(def);
                            let name_of = self.read.sym(name);
                            self.read.write(
                                name,
                                Use::Key {
                                    path: value,
                                    name: name_of,
                                    own,
                                },
                            );
                        }
                        "pair_pattern" => {
                            let (Some(key), Some(to)) = (field(name, "key"), field(name, "value")) else {
                                continue;
                            };
                            let member = self.member_of(value, key, scope);
                            if key.kind() == "property_identifier" {
                                self.read.write(key, Use::Value(member));
                            } else {
                                self.children(key, scope);
                            }
                            self.pattern(to, scope, member, kind);
                        }
                        "rest_pattern" => self.pattern(name, scope, value, kind),
                        _ => self.pattern(name, scope, value, kind),
                    }
                }
            }
            "array_pattern" => {
                for (at, part) in slots(node) {
                    let of = Expr::Part { of: value, at };
                    let of = if part.kind() == "rest_pattern" {
                        value
                    } else {
                        self.read.at(of, scope, part)
                    };
                    self.pattern(part, scope, of, kind);
                }
            }
            "assignment_pattern" => {
                if let Some(default) = field(node, "right") {
                    self.expr(default, scope);
                }
                if let Some(left) = field(node, "left") {
                    self.pattern(left, scope, value, kind);
                }
            }
            "rest_pattern" => {
                if let Some(inner) = first(node) {
                    self.pattern(inner, scope, value, kind);
                }
            }
            _ => {
                self.expr(node, scope);
            }
        }
        self.read.leave();
    }

    fn member_of(&mut self, of: ExprId, name: Node, scope: ScopeId) -> ExprId {
        let sym = self.read.sym(name);
        self.read.at(
            Expr::Member {
                of,
                name: sym,
                path: false,
                called: false,
            },
            scope,
            name,
        )
    }

    // Types with names.

    /// Starts a type, named before what's in it so it can have itself in it.
    fn start(&mut self, name: Node, kind: Kind, scope: ScopeId) -> TypeId {
        let id = self.read.facts.types.len() as TypeId;
        let def = self.read.define(name, kind, scope, 0, Bind::Type(id));
        self.read.declare(def, Vec::new(), Members::new(), Vec::new(), NONE)
    }

    fn finish(&mut self, id: TypeId, generics: Vec<Sym>, members: Members, bases: Vec<TyId>, alias: TyId) {
        let decl = &mut self.read.facts.types[id as usize];
        (decl.generics, decl.members, decl.bases, decl.alias) = (generics, members, bases, alias);
    }

    /// Reads a class. Its definition, if it has a name.
    fn class(&mut self, node: Node, scope: ScopeId) -> TyId {
        let id = match field(node, "name") {
            Some(name) => self.start(name, Kind::Class, scope),
            None => {
                let id = self.read.facts.types.len() as TypeId;
                self.read.own_type(node, scope, Members::new(), Vec::new());
                id
            }
        };
        let was = std::mem::replace(&mut self.passed, false);
        let def = self.read.facts.types[id as usize].def;
        if let Some(name) = field(node, "name") {
            self.read.list(def, node);
            self.read.owners.push(self.read.str(name).to_string());
        }
        let inner = self.read.facts.scope(scope, ScopeKind::Class(id));
        let generics = self.generics(node, inner);
        let mut bases = Vec::new();
        for part in named(node) {
            match part.kind() {
                "class_heritage" => {
                    for clause in named(part) {
                        if clause.kind() == "extends_clause" {
                            let args: Vec<TyId> = field(clause, "type_arguments")
                                .map(named)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|t| self.ty(t, inner))
                                .collect();
                            if let Some(of) = field(clause, "value") {
                                let mut of = self.expr(of, scope);
                                if !args.is_empty() {
                                    of = self.read.at(Expr::With { of, args }, scope, clause);
                                }
                                bases.push(self.read.facts.ty(TyExpr::Of(of)));
                            }
                        } else {
                            for ty in named(clause) {
                                self.ty(ty, inner);
                            }
                        }
                    }
                }
                "decorator" => self.children(part, scope),
                _ => {}
            }
        }
        let mut members = Members::new();
        self.own.push(Vec::new());
        for part in field(node, "body").map(named).unwrap_or_default() {
            self.class_part(part, inner, &mut members);
        }
        let given = self.own.pop().unwrap_or_default();
        let given = given.into_iter().map(|(name, own)| (name, vec![own])).collect();
        self.finish(id, generics, members, bases, NONE);
        self.read.facts.types[id as usize].given = given;
        if field(node, "name").is_some() {
            self.read.owners.pop();
        }
        self.passed = was;
        self.read.facts.ty(TyExpr::Own(def))
    }

    fn class_part(&mut self, node: Node, scope: ScopeId, members: &mut Members) {
        let name = field(node, "name").filter(|n| n.kind() != "computed_property_name");
        for part in named(node) {
            if matches!(part.kind(), "decorator" | "computed_property_name") {
                self.children(part, scope);
            }
        }
        match node.kind() {
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                let listed = !self.passed && !self.read.owners.is_empty();
                let depth = self.read.owners.len();
                self.read
                    .owners
                    .extend(name.filter(|_| listed).map(|n| self.read.str(n).to_string()));
                let (bind, _) = self.function(node, scope, None);
                self.read.owners.truncate(depth);
                if let Some(name) = name {
                    let def = self.read.member(name, Kind::Function, scope, bind, members);
                    if listed {
                        self.read.list(def, node);
                    }
                    if self.read.str(name) == "constructor" {
                        // `constructor(private db: Db)` is a field too.
                        for param in field(node, "parameters").map(named).unwrap_or_default() {
                            let mut cursor = param.walk();
                            let field_too = param
                                .children(&mut cursor)
                                .any(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"));
                            let Some(name) = field(param, "pattern").filter(|_| field_too) else {
                                continue;
                            };
                            let line = self.read.facts.place(name.start_byte() as u32);
                            let sym = self.read.sym(name);
                            let own = self
                                .read
                                .facts
                                .defs
                                .iter()
                                .rposition(|d| (d.line, d.col) == line && d.name == sym);
                            if let Some(own) = own {
                                members.entry(sym).or_default().push(own as DefId);
                            }
                        }
                    }
                }
            }
            "public_field_definition" | "property_signature" => {
                let ty = field(node, "type").map(|t| self.annotation(t, scope));
                let want = ty.map(|ty| self.read.at(Expr::Typed(ty), scope, node));
                let value = field(node, "value");
                let given = value.map(|v| self.value(v, scope, want));
                let bind = match (ty, given) {
                    (Some(ty), _) => Bind::Ann(ty),
                    (_, Some(given)) => Bind::Init(given),
                    _ => Bind::None,
                };
                let kind = if value.is_some_and(is_function) {
                    Kind::Function
                } else {
                    Kind::Field
                };
                if let Some(name) = name {
                    let def = self.read.member(name, kind, scope, bind, members);
                    if kind == Kind::Function {
                        self.read.list(def, node);
                    }
                }
            }
            "class_static_block" => {
                if let Some(body) = field(node, "body") {
                    self.statement(body, scope);
                }
            }
            "decorator" => {}
            "call_signature" => {
                // What it is to call something of this type.
                let (bind, _) = self.function(node, scope, None);
                let mut def = self.read.def(node, Kind::Function, scope, 0, bind);
                def.name = self.read.facts.sym("()");
                let name = def.name;
                let id = self.read.facts.hold(def);
                members.entry(name).or_default().push(id);
            }
            "index_signature" | "construct_signature" => {
                let inner = self.block(scope);
                self.generics(node, inner);
                if let Some(name) = field(node, "name") {
                    let bounds = self.read.untyped();
                    self.read.define(name, Kind::Param, inner, 0, Bind::Ann(bounds));
                }
                for part in named(node) {
                    match part.kind() {
                        "formal_parameters" => {
                            self.params(node, inner, None);
                        }
                        "type_parameters" | "identifier" => {}
                        "mapped_type_clause" => self.mapped(part, inner),
                        _ => {
                            self.annotation(part, inner);
                        }
                    }
                }
            }
            _ => self.children(node, scope),
        }
    }

    /// `[K in keyof T as …]`.
    fn mapped(&mut self, node: Node, scope: ScopeId) {
        let of = match field(node, "type") {
            Some(ty) => self.ty(ty, scope),
            None => self.read.untyped(),
        };
        if let Some(name) = field(node, "name") {
            self.read.define(name, Kind::TypeParam, scope, 0, Bind::Bounds(of));
        }
        if let Some(alias) = field(node, "alias") {
            self.ty(alias, scope);
        }
    }

    fn members(&mut self, body: Node, scope: ScopeId) -> Members {
        let mut members = Members::new();
        for part in named(body) {
            self.class_part(part, scope, &mut members);
        }
        members
    }

    fn interface(&mut self, node: Node, scope: ScopeId) {
        let Some(name) = field(node, "name") else { return };
        let id = self.start(name, Kind::Interface, scope);
        self.read.list(self.read.facts.types[id as usize].def, node);
        self.read.owners.push(self.read.str(name).to_string());
        let inner = self.read.facts.scope(scope, ScopeKind::Class(id));
        let generics = self.generics(node, inner);
        let mut bases = Vec::new();
        for part in named(node) {
            if part.kind() == "extends_type_clause" {
                for ty in named(part) {
                    bases.push(self.ty(ty, inner));
                }
            }
        }
        let members = field(node, "body").map(|b| self.members(b, inner)).unwrap_or_default();
        self.read.owners.pop();
        self.finish(id, generics, members, bases, NONE);
    }

    fn alias(&mut self, node: Node, scope: ScopeId) {
        let Some(name) = field(node, "name") else { return };
        let id = self.start(name, Kind::Alias, scope);
        self.read.list(self.read.facts.types[id as usize].def, node);
        let inner = self.block(scope);
        let generics = self.generics(node, inner);
        let of = match field(node, "value") {
            Some(ty) => self.ty(ty, inner),
            None => self.read.untyped(),
        };
        self.finish(id, generics, Members::new(), Vec::new(), of);
    }

    fn enumeration(&mut self, node: Node, scope: ScopeId) {
        let Some(name) = field(node, "name") else { return };
        let id = self.start(name, Kind::Enum, scope);
        self.read.list(self.read.facts.types[id as usize].def, node);
        let def = self.read.facts.types[id as usize].def;
        let own = self.read.facts.ty(TyExpr::Own(def));
        let inner = self.block(scope);
        let mut members = Members::new();
        for part in field(node, "body").map(named).unwrap_or_default() {
            let name = field(part, "name").unwrap_or(part);
            if let Some(value) = field(part, "value") {
                self.expr(value, inner);
            }
            if matches!(name.kind(), "property_identifier" | "string") {
                self.read
                    .member(name, Kind::Variant, inner, Bind::Ann(own), &mut members);
            }
        }
        self.finish(id, Vec::new(), members, Vec::new(), NONE);
    }

    // Types where they're used.

    /// The type in `: T`.
    fn annotation(&mut self, node: Node, scope: ScopeId) -> TyId {
        match node.kind() {
            "type_annotation"
            | "asserts_annotation"
            | "type_predicate_annotation"
            | "constraint"
            | "default_type"
            | "omitting_type_annotation"
            | "adding_type_annotation"
            | "opting_type_annotation" => match first(node) {
                Some(inner) => self.ty(inner, scope),
                None => self.read.untyped(),
            },
            _ => self.ty(node, scope),
        }
    }

    fn ty(&mut self, node: Node, scope: ScopeId) -> TyId {
        if !self.read.enter() {
            return self.read.untyped();
        }
        let ty = self.ty_in(node, scope);
        self.read.leave();
        ty
    }

    fn all(&mut self, node: Node, scope: ScopeId) -> Vec<TyId> {
        named(node).into_iter().map(|t| self.ty(t, scope)).collect()
    }

    fn known(&mut self, name: &str, args: Vec<TyId>) -> TyExpr {
        TyExpr::Named(self.read.facts.sym(name), args)
    }

    fn ty_in(&mut self, node: Node, scope: ScopeId) -> TyId {
        let what = match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.read.sym(node);
                let path = self.read.at(Expr::Name(name), scope, node);
                self.read.write(node, Use::Type(path));
                TyExpr::Path { path, args: Vec::new() }
            }
            "nested_type_identifier" => {
                let (Some(of), Some(name)) = (field(node, "module"), field(node, "name")) else {
                    return self.read.untyped();
                };
                let of = self.expr(of, scope);
                let sym = self.read.sym(name);
                let path = self.read.at(
                    Expr::Member {
                        of,
                        name: sym,
                        path: true,
                        called: false,
                    },
                    scope,
                    name,
                );
                self.read.write(name, Use::Type(path));
                TyExpr::Path { path, args: Vec::new() }
            }
            "generic_type" => {
                let args = field(node, "type_arguments")
                    .map(|a| self.all(a, scope))
                    .unwrap_or_default();
                let Some(name) = field(node, "name") else {
                    return self.read.untyped();
                };
                let base = self.ty(name, scope);
                match (self.read.str(name), args.as_slice()) {
                    (
                        "Array" | "ReadonlyArray" | "Set" | "ReadonlySet" | "Iterable" | "Iterator" | "Generator"
                        | "IterableIterator" | "WeakSet" | "ArrayLike",
                        &[of, ..],
                    ) => TyExpr::List(of),
                    ("Map" | "ReadonlyMap" | "WeakMap", &[_, _]) => self.known("Map", args),
                    ("Record", &[_, _]) => self.known("Record", args),
                    ("Promise" | "PromiseLike", &[_]) => self.known("Promise", args),
                    (
                        "Partial" | "Required" | "Readonly" | "NonNullable" | "Pick" | "Omit" | "Extract" | "Exclude",
                        &[of, ..],
                    ) => return of,
                    ("ReturnType", &[of]) => {
                        let of = self.read.at(Expr::Typed(of), scope, node);
                        TyExpr::Of(self.read.at(Expr::Call { of, args: Vec::new() }, scope, node))
                    }
                    ("InstanceType", &[of]) => return of,
                    _ => match &self.read.facts.tys[base as usize] {
                        &TyExpr::Path { path, .. } => TyExpr::Path { path, args },
                        _ => TyExpr::Unknown,
                    },
                }
            }
            "predefined_type" => match self.read.str(node) {
                "string" => self.known("str", Vec::new()),
                "number" | "boolean" | "bigint" => self.known("number", Vec::new()),
                _ => TyExpr::Unknown,
            },
            "union_type" | "intersection_type" => {
                let mut all = Vec::new();
                for part in named(node) {
                    let nothing = part.kind() == "literal_type" || matches!(self.read.str(part), "undefined" | "null");
                    let ty = self.ty(part, scope);
                    if !nothing {
                        all.push(ty);
                    }
                }
                match all[..] {
                    [one] => return one,
                    _ => TyExpr::Bounds(all),
                }
            }
            "array_type" => match first(node) {
                Some(of) => TyExpr::List(self.ty(of, scope)),
                None => TyExpr::Unknown,
            },
            "tuple_type" => TyExpr::Tuple(self.all(node, scope)),
            "required_parameter" | "optional_parameter" => {
                // `[start: number, end: number]`.
                return match field(node, "type") {
                    Some(ty) => self.annotation(ty, scope),
                    None => self.read.untyped(),
                };
            }
            "readonly_type" | "parenthesized_type" | "optional_type" => {
                return match first(node) {
                    Some(inner) => self.ty(inner, scope),
                    None => self.read.untyped(),
                };
            }
            "function_type" | "constructor_type" => {
                let inner = self.block(scope);
                self.generics(node, inner);
                let params = self.params(node, inner, None);
                let ret = field(node, "return_type")
                    .or_else(|| field(node, "type"))
                    .map(|t| self.annotation(t, inner));
                let ret = ret.unwrap_or_else(|| self.read.untyped());
                TyExpr::Fn { params, ret }
            }
            "object_type" => {
                // Its type before what's in it, for `this`.
                let ty = self.read.own_type(node, scope, Members::new(), Vec::new());
                let id = self.read.facts.types.len() - 1;
                let inner = self.block(scope);
                let was = std::mem::replace(&mut self.passed, true);
                let members = self.members(node, inner);
                self.passed = was;
                self.read.facts.types[id].members = members;
                return ty;
            }
            "type_query" => match first(node) {
                Some(of) => TyExpr::Of(self.expr(of, scope)),
                None => TyExpr::Unknown,
            },
            "lookup_type" => {
                let all = named(node);
                let of = all.first().map(|&n| self.ty(n, scope));
                let (Some(of), Some(&at)) = (of, all.get(1)) else {
                    return self.read.untyped();
                };
                let of = self.read.at(Expr::Typed(of), scope, node);
                let key = first(at).filter(|n| at.kind() == "literal_type" && n.kind() == "string");
                match key {
                    Some(key) => {
                        let (text, _) = self.quoted(key);
                        let name = self.read.facts.sym(&text);
                        TyExpr::Of(self.read.at(
                            Expr::Member {
                                of,
                                name,
                                path: false,
                                called: false,
                            },
                            scope,
                            key,
                        ))
                    }
                    None => {
                        self.ty(at, scope);
                        TyExpr::Of(self.read.at(Expr::Index(of), scope, node))
                    }
                }
            }
            "conditional_type" => {
                let inner = self.block(scope);
                for part in ["left", "right"] {
                    if let Some(part) = field(node, part) {
                        self.ty(part, inner);
                    }
                }
                let all = ["consequence", "alternative"]
                    .iter()
                    .filter_map(|p| field(node, p))
                    .map(|p| self.ty(p, inner))
                    .collect();
                TyExpr::Any(all)
            }
            "infer_type" => {
                if let Some(name) = first(node) {
                    let bounds = match node.named_child(1) {
                        Some(ty) => self.ty(ty, scope),
                        None => self.read.untyped(),
                    };
                    self.read.define(name, Kind::TypeParam, scope, 0, Bind::Bounds(bounds));
                }
                TyExpr::Unknown
            }
            "this_type" => {
                let this = self.read.at(Expr::SelfValue, scope, node);
                TyExpr::Of(this)
            }
            "type_predicate" => {
                if let Some(name) = field(node, "name").filter(|n| n.kind() == "identifier") {
                    self.expr(name, scope);
                }
                if let Some(ty) = field(node, "type") {
                    self.ty(ty, scope);
                }
                self.known("number", Vec::new())
            }
            "literal_type" => match first(node).map(|n| n.kind()) {
                Some("string") => self.known("str", Vec::new()),
                _ => TyExpr::Unknown,
            },
            _ => {
                for part in named(node) {
                    self.annotation(part, scope);
                }
                TyExpr::Unknown
            }
        };
        self.read.facts.ty(what)
    }

    // Expressions.

    fn expr(&mut self, node: Node, scope: ScopeId) -> ExprId {
        self.value(node, scope, None)
    }

    /// Reads an expression where a `want` is known.
    fn value(&mut self, node: Node, scope: ScopeId, want: Want) -> ExprId {
        if !self.read.enter() {
            return NONE;
        }
        let expr = self.value_in(node, scope, want);
        self.read.leave();
        expr
    }

    fn value_in(&mut self, node: Node, scope: ScopeId, want: Want) -> ExprId {
        let what = match node.kind() {
            "identifier" | "shorthand_property_identifier" | "type_identifier" => {
                let name = self.read.sym(node);
                let expr = self.read.at(Expr::Name(name), scope, node);
                if self.read.str(node) != "undefined" {
                    self.read.write(node, Use::Value(expr));
                }
                return expr;
            }
            "this" => match self.this.last() {
                Some(&Some(ty)) => Expr::Typed(ty),
                _ => Expr::SelfValue,
            },
            "super" => Expr::Super,
            "member_expression" | "nested_identifier" => {
                let (Some(of), Some(name)) = (field(node, "object"), field(node, "property")) else {
                    return self.read.unknown(scope, node);
                };
                if self.read.str(node) == "module.exports" {
                    return self.read.unknown(scope, node);
                }
                let of = self.expr(of, scope);
                let called = node
                    .parent()
                    .is_some_and(|p| p.kind() == "call_expression" && field(p, "function") == Some(node));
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
            "subscript_expression" => {
                let of = field(node, "object").map_or(NONE, |o| self.expr(o, scope));
                if let Some(index) = field(node, "index") {
                    self.expr(index, scope);
                }
                Expr::Index(of)
            }
            "call_expression" => {
                let was = std::mem::replace(&mut self.passed, self.inside);
                let call = self.call(node, scope);
                self.passed = was;
                return call;
            }
            "new_expression" => {
                let Some(constructor) = field(node, "constructor") else {
                    return self.read.unknown(scope, node);
                };
                let mut of = self.expr(constructor, scope);
                let types = field(node, "type_arguments")
                    .map(|a| self.all(a, scope))
                    .unwrap_or_default();
                let args = self.args(node, scope, of);
                match (self.read.str(constructor), types.as_slice(), args.as_slice()) {
                    ("Map" | "WeakMap", _, _) => {
                        let ty = self.known("Map", types);
                        Expr::Typed(self.read.facts.ty(ty))
                    }
                    ("Set" | "Array", &[of], _) => Expr::Typed(self.read.facts.ty(TyExpr::List(of))),
                    ("Set", _, &[given, ..]) => {
                        let each = self.read.at(Expr::Each(given), scope, node);
                        let each = self.read.facts.ty(TyExpr::Of(each));
                        Expr::Typed(self.read.facts.ty(TyExpr::List(each)))
                    }
                    ("Promise", _, _) => {
                        let ty = self.known("Promise", types);
                        Expr::Typed(self.read.facts.ty(ty))
                    }
                    _ => {
                        if !types.is_empty() {
                            of = self.read.at(Expr::With { of, args: types }, scope, node);
                        }
                        Expr::Make(of)
                    }
                }
            }
            "object" => return self.object(node, scope, want),
            "array" => {
                let each = want.map(|of| self.read.at(Expr::Index(of), scope, node));
                let all = named(node).into_iter().map(|e| self.value(e, scope, each)).collect();
                Expr::Array(all)
            }
            "spread_element" => {
                let of = first(node).map_or(NONE, |n| self.expr(n, scope));
                Expr::Each(of)
            }
            "arrow_function" | "function_expression" | "generator_function" => {
                // Held first, for its parameters to ask what it's given.
                let closure = self.read.unknown(scope, node);
                let mut inner = scope;
                let (bind, returns) = {
                    if let Some(name) = field(node, "name") {
                        // Only the function itself can see its name.
                        inner = self.block(scope);
                        self.read.define(name, Kind::Function, inner, 0, Bind::Init(closure));
                    }
                    self.function(node, inner, Some((closure, want)))
                };
                let Bind::Func(at) = bind else { return closure };
                let func = &self.read.facts.fns[at as usize];
                let params = func.params.clone();
                let ret = if field(node, "return_type").is_some() {
                    func.ret
                } else {
                    NONE
                };
                let body = self.read.at(Expr::Any(returns), scope, node);
                self.read.facts.exprs[closure as usize] = Expr::Closure {
                    params,
                    ret,
                    body,
                    call: NONE,
                    at: 0,
                };
                return closure;
            }
            "class" => {
                let inner = self.block(scope);
                Expr::Typed(self.class(node, inner))
            }
            "await_expression" => {
                let of = first(node).map_or(NONE, |n| self.expr(n, scope));
                Expr::Await(of)
            }
            "as_expression" | "satisfies_expression" | "type_assertion" => {
                let mut value = NONE;
                let mut ty = None;
                for (at, part) in named(node).into_iter().enumerate() {
                    let typed = if node.kind() == "type_assertion" {
                        at == 0
                    } else {
                        at == 1
                    };
                    if typed {
                        let part = if part.kind() == "type_arguments" {
                            first(part).unwrap_or(part)
                        } else {
                            part
                        };
                        ty = Some(self.ty(part, scope));
                    } else {
                        value = self.expr(part, scope);
                    }
                }
                match ty {
                    Some(ty) if node.kind() != "satisfies_expression" => Expr::Typed(ty),
                    _ => return value,
                }
            }
            "parenthesized_expression" | "non_null_expression" => {
                return first(node).map_or(NONE, |n| self.value(n, scope, want));
            }
            "ternary_expression" => {
                if let Some(condition) = field(node, "condition") {
                    self.expr(condition, scope);
                }
                let all = ["consequence", "alternative"]
                    .iter()
                    .filter_map(|p| field(node, p))
                    .map(|p| self.value(p, scope, want))
                    .collect();
                Expr::Any(all)
            }
            "binary_expression" => {
                let left = field(node, "left").map_or(NONE, |n| self.expr(n, scope));
                let right = field(node, "right").map_or(NONE, |n| self.value(n, scope, want));
                match field(node, "operator").map(|o| o.kind()) {
                    Some("||" | "??") => Expr::Any(vec![left, right]),
                    Some("&&") => Expr::Any(vec![right]),
                    Some("+" | "-" | "*" | "/" | "%") => Expr::Any(vec![left, right]),
                    _ => Expr::Lit(Lit::Bool),
                }
            }
            "assignment_expression" => {
                let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
                    return self.read.unknown(scope, node);
                };
                let to = self.expr(left, scope);
                let depth = self.read.owners.len();
                let name = field(left, "property").filter(|n| n.kind() == "property_identifier");
                if let (Some(of), Some(name), false) = (field(left, "object"), name, self.inside)
                    && matches!(right.kind(), "object" | "arrow_function" | "function_expression")
                {
                    // `Row.prototype.draw = function () {}`, `window.app = {}`.
                    let of = self.read.str(of);
                    let of = of.strip_suffix(".prototype").unwrap_or(of);
                    let plain = of.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'));
                    if plain
                        && !matches!(
                            of,
                            "this" | "exports" | "module.exports" | "window" | "self" | "globalThis"
                        )
                    {
                        self.read.owners.push(of.to_string());
                    }
                    if right.kind() != "object" {
                        let def = self.read.def(name, Kind::Function, scope, 0, Bind::None);
                        let def = self.read.facts.hold(def);
                        self.read.list(def, node);
                    }
                    self.read.owners.push(self.read.str(name).to_string());
                }
                let value = self.value(right, scope, Some(to));
                self.read.owners.truncate(depth);
                self.assigned(left, right, value, scope);
                return value;
            }
            "sequence_expression" => {
                let all: Vec<ExprId> = named(node).into_iter().map(|n| self.expr(n, scope)).collect();
                return all.last().copied().unwrap_or(NONE);
            }
            "string" | "template_string" => {
                self.children(node, scope);
                Expr::Lit(Lit::Str)
            }
            "number" => Expr::Lit(Lit::Number),
            "true" | "false" => Expr::Lit(Lit::Bool),
            "string_fragment" | "escape_sequence" | "regex" | "property_identifier" | "statement_identifier" => {
                Expr::Unknown
            }
            "jsx_opening_element" | "jsx_self_closing_element" | "jsx_closing_element" => {
                self.markup(node, scope);
                Expr::Unknown
            }
            "jsx_element"
            | "jsx_expression"
            | "template_substitution"
            | "arguments"
            | "decorator"
            | "unary_expression"
            | "update_expression"
            | "augmented_assignment_expression"
            | "yield_expression" => {
                for child in named(node) {
                    self.expr(child, scope);
                }
                Expr::Unknown
            }
            "object_pattern" | "array_pattern" => {
                // `[a, b] = [b, a]`: names there are already names.
                self.taken(node, scope);
                Expr::Unknown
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

    fn taken(&mut self, node: Node, scope: ScopeId) {
        for part in named(node) {
            match part.kind() {
                "shorthand_property_identifier_pattern" => {
                    let name = self.read.sym(part);
                    let expr = self.read.at(Expr::Name(name), scope, part);
                    self.read.write(part, Use::Value(expr));
                }
                "object_pattern"
                | "array_pattern"
                | "object_assignment_pattern"
                | "assignment_pattern"
                | "rest_pattern" => self.taken(part, scope),
                "pair_pattern" => {
                    if let Some(value) = field(part, "value") {
                        match value.kind() {
                            "object_pattern" | "array_pattern" | "assignment_pattern" => self.taken(value, scope),
                            _ => {
                                self.expr(value, scope);
                            }
                        }
                    }
                }
                _ => {
                    self.expr(part, scope);
                }
            }
        }
    }

    /// `this.x = …` in a class gives it an `x`, and `exports.x = …` the file.
    fn assigned(&mut self, left: Node, right: Node, value: ExprId, scope: ScopeId) {
        if self.read.str(left) == "module.exports" {
            self.read.facts.exports = Some(value);
            return;
        }
        let (Some(of), Some(name)) = (field(left, "object"), field(left, "property")) else {
            return;
        };
        if !matches!(name.kind(), "property_identifier" | "private_property_identifier") {
            return;
        }
        match self.read.str(of) {
            "this" => {
                let sym = self.read.sym(name);
                let Some(own) = self.own.last() else { return };
                if own.iter().any(|(n, _)| *n == sym) {
                    return;
                }
                let def = self.read.def(name, Kind::Field, scope, 0, Bind::Init(value));
                let id = self.read.facts.hold(def);
                if let Some(own) = self.own.last_mut() {
                    own.push((sym, id));
                }
            }
            "exports" | "module.exports" => {
                let sym = self.read.sym(name);
                if !self.read.facts.by_name.contains_key(&(0, sym)) {
                    let kind = if is_function(right) {
                        Kind::Function
                    } else {
                        Kind::Const
                    };
                    let def = self.read.def(name, kind, 0, 0, Bind::Init(value));
                    self.read.facts.define(def);
                }
            }
            _ => {}
        }
    }

    fn args(&mut self, node: Node, scope: ScopeId, of: ExprId) -> Vec<ExprId> {
        let Some(list) = field(node, "arguments") else {
            return Vec::new();
        };
        if list.kind() != "arguments" {
            // A tagged template.
            self.expr(list, scope);
            return Vec::new();
        }
        let mut all = Vec::new();
        for (at, arg) in named(list).into_iter().enumerate() {
            let want = match arg.kind() {
                // Its parameters ask the call itself.
                kind if is_function(arg) || !matches!(kind, "object" | "array") => None,
                _ => Some(self.read.at(Expr::Taken { of, at: at as u32 }, scope, arg)),
            };
            all.push(self.value(arg, scope, want));
        }
        all
    }

    fn call(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let Some(function) = field(node, "function") else {
            return self.read.unknown(scope, node);
        };
        let list = field(node, "arguments").map(named).unwrap_or_default();
        if matches!(self.read.str(function), "require" | "import")
            && let [file] = list[..]
            && file.kind() == "string"
        {
            return self.module(file);
        }
        let mut of = self.expr(function, scope);
        if function.kind() == "super" {
            self.read.write(function, Use::Value(of));
        }
        if self.read.testing
            && let Some(call) = self.test(node, function, &list, scope)
        {
            return call;
        }
        if let Some(types) = field(node, "type_arguments") {
            let args = self.all(types, scope);
            // `useState<Row[]>([])`, `useRef<Row>(null)`.
            if let ("useState" | "useRef" | "React.useState" | "React.useRef", &[ty]) =
                (self.read.str(function), args.as_slice())
            {
                self.args(node, scope, of);
                let ty = if self.read.str(function).ends_with("State") {
                    let other = self.read.untyped();
                    TyExpr::Tuple(vec![ty, other])
                } else {
                    let mut members = Members::new();
                    let name = self.read.facts.sym("current");
                    let mut def = self.read.def(function, Kind::Field, scope, 0, Bind::Ann(ty));
                    def.name = name;
                    let id = self.read.facts.hold(def);
                    members.insert(name, vec![id]);
                    let ty = self.read.own_type(function, scope, members, Vec::new());
                    return self.read.at(Expr::Typed(ty), scope, node);
                };
                let ty = self.read.facts.ty(ty);
                return self.read.at(Expr::Typed(ty), scope, node);
            }
            of = self.read.at(Expr::With { of, args }, scope, node);
        }
        let args = self.args(node, scope, of);
        let call = self.read.at(Expr::Call { of, args: args.clone() }, scope, node);
        for (i, arg) in args.into_iter().enumerate() {
            if let Some(Expr::Closure { call: own, at, .. }) = self.read.facts.exprs.get_mut(arg as usize) {
                (*own, *at) = (call, i as u32);
            }
        }
        call
    }

    /// `test("adds", () => {})` and `describe("sums", () => {})`: a function
    /// by that name, and what others are in.
    fn test(&mut self, node: Node, function: Node, args: &[Node], scope: ScopeId) -> Option<ExprId> {
        // `it.each(rows)("adds %i", …)`, `test.skip(…)`.
        let mut root = function;
        while let Some(inner) = field(root, "function").or_else(|| field(root, "object")) {
            root = inner;
        }
        let called = self.read.str(root);
        let group = matches!(called, "describe" | "suite" | "context");
        let one = matches!(called, "test" | "it" | "bench" | "specify");
        let around = matches!(
            called,
            "beforeEach" | "afterEach" | "beforeAll" | "afterAll" | "before" | "after"
        );
        args.iter().find(|a| is_function(**a))?;
        let titled = args
            .first()
            .filter(|a| matches!(a.kind(), "string" | "template_string"))
            .copied();
        let place = match titled {
            Some(title) if group || one => title,
            None if around => root,
            _ => return None,
        };
        let title = self.quoted(place).0;
        if !group {
            let mut def = self.read.def(place, Kind::Function, scope, 0, Bind::None);
            def.name = self.read.facts.sym(&title);
            let def = self.read.facts.hold(def);
            self.read.list(def, node);
        }
        // A group is one owner with those it's in, `parser › numbers`.
        let was = self.read.owners.clone();
        if group {
            let whole = match &was[..] {
                [outer] => format!("{outer} › {title}"),
                _ => title,
            };
            self.read.owners = vec![whole];
        } else {
            self.read.owners.push(title);
        }
        for &arg in args {
            self.expr(arg, scope);
        }
        self.read.owners = was;
        Some(self.read.unknown(scope, node))
    }

    /// `{ id: 1, name }`, a type of its own.
    fn object(&mut self, node: Node, scope: ScopeId, want: Want) -> ExprId {
        let ty = self.read.own_type(node, scope, Members::new(), Vec::new());
        let id = self.read.facts.types.len() as TypeId - 1;
        let inner = self.read.facts.scope(scope, ScopeKind::Class(id));
        let mut members = Members::new();
        let mut bases = Vec::new();
        self.own.push(Vec::new());
        for part in named(node) {
            match part.kind() {
                "pair" => {
                    let (Some(key), Some(value)) = (field(part, "key"), field(part, "value")) else {
                        continue;
                    };
                    let plain = key.kind() == "property_identifier";
                    let want = want
                        .filter(|_| plain)
                        .map(|of| (of, self.member_of(of, key, scope)))
                        .map(|(of, member)| (of, Some(member)));
                    let runs = plain && is_function(value) && !self.passed;
                    if runs {
                        self.read.owners.push(self.read.str(key).to_string());
                    }
                    let given = self.value(value, inner, want.and_then(|w| w.1));
                    if runs {
                        self.read.owners.pop();
                    }
                    if !plain {
                        if key.kind() == "computed_property_name" {
                            self.children(key, scope);
                        }
                        continue;
                    }
                    let kind = if is_function(value) {
                        Kind::Function
                    } else {
                        Kind::Field
                    };
                    let def = self.read.def(key, kind, inner, 0, Bind::Init(given));
                    let name = def.name;
                    let own = self.read.facts.hold(def);
                    if runs {
                        self.read.list(own, part);
                    }
                    members.entry(name).or_default().push(own);
                    self.read.write(
                        key,
                        match want {
                            Some((path, _)) => Use::Key { path, name, own },
                            None => Use::Def(own),
                        },
                    );
                }
                "shorthand_property_identifier" => {
                    let value = self.expr(part, scope);
                    let def = self.read.def(part, Kind::Field, inner, 0, Bind::Init(value));
                    let name = def.name;
                    let own = self.read.facts.hold(def);
                    members.entry(name).or_default().push(own);
                }
                "method_definition" => self.class_part(part, inner, &mut members),
                "spread_element" => {
                    if let Some(of) = first(part) {
                        let of = self.expr(of, scope);
                        bases.push(self.read.facts.ty(TyExpr::Of(of)));
                    }
                }
                _ => {
                    self.expr(part, scope);
                }
            }
        }
        self.own.pop();
        let decl = &mut self.read.facts.types[id as usize];
        (decl.members, decl.bases) = (members, bases);
        let own = self.read.at(Expr::Typed(ty), scope, node);
        match want {
            Some(want) => self.read.at(Expr::Any(vec![want, own]), scope, node),
            None => own,
        }
    }

    /// `<Row id={1}>`: the component, and what it takes.
    fn markup(&mut self, node: Node, scope: ScopeId) {
        let mut of = None;
        if let Some(name) = field(node, "name") {
            let plain = name.kind() == "identifier" && self.read.str(name).starts_with(|c: char| c.is_lowercase());
            if !plain {
                of = Some(self.expr(name, scope));
            }
        }
        if let Some(types) = field(node, "type_arguments") {
            self.all(types, scope);
        }
        let takes = of.map(|of| self.read.at(Expr::Taken { of, at: 0 }, scope, node));
        for part in fields(node, "attribute") {
            if part.kind() != "jsx_attribute" {
                self.expr(part, scope);
                continue;
            }
            let all = named(part);
            let mut want = None;
            if let (Some(takes), Some(&name)) = (takes, all.first())
                && name.kind() == "property_identifier"
            {
                let member = self.member_of(takes, name, scope);
                let sym = self.read.sym(name);
                self.read.write(
                    name,
                    Use::Key {
                        path: takes,
                        name: sym,
                        own: NONE,
                    },
                );
                want = Some(member);
            }
            let was = std::mem::replace(&mut self.passed, self.inside);
            for &value in all.iter().skip(1) {
                match first(value).filter(|_| value.kind() == "jsx_expression") {
                    Some(inner) => self.value(inner, scope, want),
                    None => self.expr(value, scope),
                };
            }
            self.passed = was;
        }
    }
}
