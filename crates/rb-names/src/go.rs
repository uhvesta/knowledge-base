//! Reads a Go file's names.

use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::read::{Members, Reader, field, fields, first, named};

pub fn read(path: &str, text: &str) -> Facts {
    let mut parser = Parser::new();
    let mut facts = Facts::new(text);
    if parser.set_language(&tree_sitter_go::LANGUAGE.into()).is_err() {
        return facts;
    }
    if let Some(tree) = parser.parse(text, None) {
        let mut reader = Reader::new(text, &mut facts);
        reader.testing = path.ends_with("_test.go");
        Go(reader).file(tree.root_node());
    }
    facts
}

struct Go<'a>(Reader<'a>);

/// What's in a `literal_element`.
fn bare(node: Node) -> Node {
    match node.kind() {
        "literal_element" => first(node).unwrap_or(node),
        _ => node,
    }
}

impl Go<'_> {
    fn file(&mut self, root: Node) {
        for item in named(root) {
            match item.kind() {
                "package_clause" => {
                    if let Some(name) = first(item) {
                        self.0.facts.package = Some(self.0.sym(name));
                    }
                }
                "import_declaration" => self.imports(item),
                "function_declaration" => self.function(item),
                "method_declaration" => self.method(item),
                _ => self.statement(item, 0),
            }
        }
    }

    fn imports(&mut self, node: Node) {
        for part in named(node) {
            if part.kind() != "import_spec" {
                self.imports(part);
                continue;
            }
            let Some(path) = field(part, "path") else { continue };
            let spec = self.0.str(path).trim_matches(['"', '`']).to_string();
            let sym = self.0.facts.sym(&spec);
            let module = self.0.at(Expr::File(sym), 0, path);
            self.0.write(path, Use::Either(module));
            let at = self.0.facts.imports.len() as u32;
            let alias = field(part, "name");
            let glob = alias.is_some_and(|a| a.kind() == "dot");
            self.0.facts.imports.push(Import { path: module, glob });
            match alias {
                _ if glob => self.0.facts.globs.push((0, at)),
                Some(name) if name.kind() == "package_identifier" => {
                    let def = self.0.def(name, Kind::Import, 0, 0, Bind::Import(at));
                    self.0.facts.define(def);
                    self.0.write(name, Use::Either(module));
                }
                Some(_) => {}
                None => {
                    // `example.com/yaml/v3` is `yaml`.
                    let mut parts = spec.rsplit('/');
                    let mut last = parts.next().unwrap_or_default();
                    if last.strip_prefix('v').is_some_and(|v| v.parse::<u32>().is_ok()) {
                        last = parts.next().unwrap_or(last);
                    }
                    let mut def = self.0.def(path, Kind::Import, 0, 0, Bind::Import(at));
                    def.name = self.0.facts.sym(last);
                    self.0.facts.define(def);
                }
            }
        }
    }

    fn block(&mut self, scope: ScopeId) -> ScopeId {
        self.0.facts.scope(scope, ScopeKind::Block)
    }

    fn generics(&mut self, node: Node, scope: ScopeId) -> Vec<Sym> {
        let mut all = Vec::new();
        for part in field(node, "type_parameters").map(named).unwrap_or_default() {
            let bounds = field(part, "type").map(|t| self.ty(t, scope));
            for name in fields(part, "name") {
                let bounds = bounds.unwrap_or_else(|| self.0.untyped());
                self.0.define(name, Kind::TypeParam, scope, 0, Bind::Bounds(bounds));
                all.push(self.0.sym(name));
            }
        }
        all
    }

    fn function(&mut self, node: Node) {
        let Some(name) = field(node, "name") else { return };
        let scope = self.block(0);
        let generics = self.generics(node, scope);
        let bind = self.signature(node, scope, generics);
        let def = self.0.define(name, Kind::Function, 0, 0, bind);
        self.0.list(def, node);
        if let Some(body) = field(node, "body") {
            self.children(body, scope);
        }
    }

    fn method(&mut self, node: Node) {
        let Some(name) = field(node, "name") else { return };
        let scope = self.block(0);
        let mut target = NONE;
        let mut owner = None;
        let mut generics = Vec::new();
        for part in field(node, "receiver").map(named).unwrap_or_default() {
            let Some(ty) = field(part, "type") else { continue };
            // `(s *Stack[T])` names T.
            let inner = if ty.kind() == "pointer_type" {
                first(ty).unwrap_or(ty)
            } else {
                ty
            };
            for arg in field(inner, "type_arguments").map(named).unwrap_or_default() {
                let arg = if arg.kind() == "type_elem" {
                    first(arg).unwrap_or(arg)
                } else {
                    arg
                };
                let bounds = self.0.untyped();
                let def = self.0.def(arg, Kind::TypeParam, scope, 0, Bind::Bounds(bounds));
                generics.push(def.name);
                self.0.facts.define(def);
            }
            target = self.ty(ty, scope);
            let named = field(inner, "type").unwrap_or(inner);
            owner = Some(self.0.str(named).to_string());
            for name in fields(part, "name") {
                self.0.define(name, Kind::Param, scope, 0, Bind::Ann(target));
            }
        }
        let bind = self.signature(node, scope, Vec::new());
        let mut members = Members::new();
        let def = self.0.member(name, Kind::Function, 0, bind, &mut members);
        self.0.owners.extend(owner);
        self.0.list(def, node);
        self.0.owners.clear();
        if target != NONE {
            self.0.facts.impls.push(Impl {
                target,
                of_trait: NONE,
                generics,
                members,
                scope,
            });
        }
        if let Some(body) = field(node, "body") {
            self.children(body, scope);
        }
    }

    /// Reads what a function takes and gives, its parameters into `scope`.
    fn signature(&mut self, node: Node, scope: ScopeId, generics: Vec<Sym>) -> Bind {
        let (params, ret) = self.takes(node, scope, true);
        self.0.func(Func {
            params,
            ret,
            generics,
            ..Func::default()
        })
    }

    fn takes(&mut self, node: Node, scope: ScopeId, define: bool) -> (Vec<TyId>, TyId) {
        let params = field(node, "parameters")
            .map(|p| self.params(p, scope, define))
            .unwrap_or_default();
        let ret = match field(node, "result") {
            Some(list) if list.kind() == "parameter_list" => {
                let all = self.params(list, scope, define);
                match all[..] {
                    [one] => one,
                    _ => self.0.facts.ty(TyExpr::Tuple(all)),
                }
            }
            Some(ty) => self.ty(ty, scope),
            None => self.0.untyped(),
        };
        (params, ret)
    }

    fn params(&mut self, list: Node, scope: ScopeId, define: bool) -> Vec<TyId> {
        let mut all = Vec::new();
        for part in named(list) {
            let Some(ty) = field(part, "type") else { continue };
            let mut ty = self.ty(ty, scope);
            if part.kind() == "variadic_parameter_declaration" {
                ty = self.0.facts.ty(TyExpr::List(ty));
            }
            let names = fields(part, "name");
            all.extend(std::iter::repeat_n(ty, names.len().max(1)));
            for name in names {
                if define {
                    self.0.define(name, Kind::Param, scope, 0, Bind::Ann(ty));
                } else {
                    // `func(name string)` as a type: nothing can use it.
                    let def = self.0.def(name, Kind::Param, scope, 0, Bind::Ann(ty));
                    let id = self.0.facts.hold(def);
                    self.0.write(name, Use::Def(id));
                }
            }
        }
        all
    }

    // Types.

    fn ty(&mut self, node: Node, scope: ScopeId) -> TyId {
        if !self.0.enter() {
            return self.0.untyped();
        }
        let ty = self.ty_in(node, scope);
        self.0.leave();
        ty
    }

    fn ty_in(&mut self, node: Node, scope: ScopeId) -> TyId {
        let one = |this: &mut Self, name: &str| match field(node, name) {
            Some(n) => this.ty(n, scope),
            None => this.0.untyped(),
        };
        let what = match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.0.sym(node);
                let path = self.0.at(Expr::Name(name), scope, node);
                self.0.write(node, Use::Type(path));
                TyExpr::Path { path, args: Vec::new() }
            }
            "qualified_type" => {
                let (Some(package), Some(name)) = (field(node, "package"), field(node, "name")) else {
                    return self.0.untyped();
                };
                let sym = self.0.sym(package);
                let of = self.0.at(Expr::Name(sym), scope, package);
                self.0.write(package, Use::Value(of));
                let sym = self.0.sym(name);
                let path = self.0.at(
                    Expr::Member {
                        of,
                        name: sym,
                        path: true,
                        called: false,
                    },
                    scope,
                    name,
                );
                self.0.write(name, Use::Type(path));
                TyExpr::Path { path, args: Vec::new() }
            }
            "generic_type" => {
                let base = one(self, "type");
                let args: Vec<TyId> = field(node, "type_arguments")
                    .map(named)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| self.ty(a, scope))
                    .collect();
                match &self.0.facts.tys[base as usize] {
                    &TyExpr::Path { path, .. } => TyExpr::Path { path, args },
                    _ => TyExpr::Unknown,
                }
            }
            "pointer_type" | "parenthesized_type" | "negated_type" => {
                return match first(node) {
                    Some(inner) => self.ty(inner, scope),
                    None => self.0.untyped(),
                };
            }
            "slice_type" | "array_type" | "implicit_length_array_type" => {
                if let Some(length) = field(node, "length") {
                    self.expr(length, scope);
                }
                TyExpr::List(one(self, "element"))
            }
            "channel_type" => TyExpr::List(one(self, "value")),
            "map_type" => {
                let args = vec![one(self, "key"), one(self, "value")];
                TyExpr::Named(self.0.facts.sym("Map"), args)
            }
            "function_type" => {
                let inner = self.block(scope);
                let (params, ret) = self.takes(node, inner, false);
                TyExpr::Fn { params, ret }
            }
            "struct_type" => {
                let (members, bases) = self.structure(node, scope);
                return self.0.own_type(node, scope, members, bases);
            }
            "interface_type" => {
                let (members, bases) = self.interface(node, scope);
                return self.0.own_type(node, scope, members, bases);
            }
            "type_elem" => {
                let all: Vec<TyId> = named(node).into_iter().map(|t| self.ty(t, scope)).collect();
                match all[..] {
                    [one] => return one,
                    _ => TyExpr::Bounds(all),
                }
            }
            _ => {
                self.children(node, scope);
                TyExpr::Unknown
            }
        };
        self.0.facts.ty(what)
    }

    fn structure(&mut self, node: Node, scope: ScopeId) -> (Members, Vec<TyId>) {
        let mut members = Members::new();
        let mut bases = Vec::new();
        for list in named(node) {
            for part in named(list) {
                let Some(of) = field(part, "type") else { continue };
                let ty = self.ty(of, scope);
                let names = fields(part, "name");
                for &name in &names {
                    self.0.member(name, Kind::Field, scope, Bind::Ann(ty), &mut members);
                }
                if names.is_empty() {
                    // An embedded type is a field by its own name, and its
                    // members are this one's.
                    let mut name = of;
                    while let Some(inner) = field(name, "name").or_else(|| field(name, "type")) {
                        name = inner;
                    }
                    let def = self.0.def(name, Kind::Field, scope, 0, Bind::Ann(ty));
                    let sym = def.name;
                    let id = self.0.facts.hold(def);
                    members.entry(sym).or_default().push(id);
                    bases.push(ty);
                }
            }
        }
        (members, bases)
    }

    fn interface(&mut self, node: Node, scope: ScopeId) -> (Members, Vec<TyId>) {
        let mut members = Members::new();
        let mut bases = Vec::new();
        for part in named(node) {
            if part.kind() == "method_elem" {
                let Some(name) = field(part, "name") else { continue };
                let inner = self.block(scope);
                let (params, ret) = self.takes(part, inner, false);
                let bind = self.0.func(Func {
                    params,
                    ret,
                    ..Func::default()
                });
                let def = self.0.member(name, Kind::Function, scope, bind, &mut members);
                if !self.0.owners.is_empty() {
                    self.0.list(def, part);
                }
            } else {
                bases.push(self.ty(part, scope));
            }
        }
        (members, bases)
    }

    fn type_spec(&mut self, node: Node, scope: ScopeId) {
        let (Some(name), Some(of)) = (field(node, "name"), field(node, "type")) else {
            return;
        };
        let inner = self.block(scope);
        // Named before what's in it, so a type can have itself in it.
        let id = self.0.facts.types.len() as TypeId;
        let kind = match of.kind() {
            "struct_type" => Kind::Struct,
            "interface_type" => Kind::Interface,
            _ => Kind::Alias,
        };
        let from = if scope == 0 { 0 } else { node.start_byte() as u32 };
        let def = self.0.define(name, kind, scope, from, Bind::Type(id));
        self.0.declare(def, Vec::new(), Members::new(), Vec::new(), NONE);
        if scope == 0 {
            self.0.list(def, node);
            self.0.owners.push(self.0.str(name).to_string());
        }
        let generics = self.generics(node, inner);
        let (members, bases, alias) = match of.kind() {
            "struct_type" => {
                let (members, bases) = self.structure(of, inner);
                (members, bases, NONE)
            }
            "interface_type" => {
                let (members, bases) = self.interface(of, inner);
                (members, bases, NONE)
            }
            _ => (Members::new(), Vec::new(), self.ty(of, inner)),
        };
        let decl = &mut self.0.facts.types[id as usize];
        (decl.generics, decl.members, decl.bases, decl.alias) = (generics, members, bases, alias);
        self.0.owners.clear();
    }

    // Statements.

    fn children(&mut self, node: Node, scope: ScopeId) {
        for child in named(node) {
            self.statement(child, scope);
        }
    }

    fn statement(&mut self, node: Node, scope: ScopeId) {
        if !self.0.enter() {
            return;
        }
        self.statement_in(node, scope);
        self.0.leave();
    }

    fn statement_in(&mut self, node: Node, scope: ScopeId) {
        match node.kind() {
            "type_spec" | "type_alias" => self.type_spec(node, scope),
            "const_spec" | "var_spec" => {
                let kind = if node.kind() == "const_spec" {
                    Kind::Const
                } else {
                    Kind::Variable
                };
                let ty = field(node, "type").map(|t| self.ty(t, scope));
                let values = field(node, "value").map(|v| self.list(v, scope)).unwrap_or_default();
                let from = if scope == 0 { 0 } else { node.end_byte() as u32 };
                let names = fields(node, "name");
                for (i, &name) in names.iter().enumerate() {
                    let bind = match ty {
                        Some(ty) => Bind::Ann(ty),
                        None => self.nth(&values, i, names.len(), scope, name),
                    };
                    let def = self.0.define(name, kind, scope, from, bind);
                    if scope == 0 && kind == Kind::Const && self.0.str(name) != "_" {
                        self.0.list(def, node);
                    }
                }
            }
            "short_var_declaration" => {
                let values = field(node, "right").map(|v| self.list(v, scope)).unwrap_or_default();
                let names = field(node, "left").map(named).unwrap_or_default();
                self.declared(&names, &values, node.end_byte() as u32, scope);
            }
            "block" | "communication_case" | "expression_case" | "default_case" => {
                let inner = self.block(scope);
                self.children(node, inner);
            }
            "receive_statement" => {
                let value = field(node, "right").map(|v| self.expr(v, scope));
                let names = field(node, "left").map(named).unwrap_or_default();
                let new = node.child(1).is_some_and(|n| n.kind() == ":=");
                if new {
                    let values: Vec<ExprId> = value.into_iter().collect();
                    self.declared(&names, &values, node.end_byte() as u32, scope);
                } else {
                    for name in names {
                        self.expr(name, scope);
                    }
                }
            }
            "if_statement" | "for_statement" | "expression_switch_statement" | "select_statement" => {
                let inner = self.block(scope);
                self.children(node, inner);
            }
            "range_clause" => {
                let of = field(node, "right").map(|v| self.expr(v, scope));
                let names = field(node, "left").map(named).unwrap_or_default();
                let mut cursor = node.walk();
                let new = node.children(&mut cursor).any(|n| n.kind() == ":=");
                for (at, name) in names.into_iter().enumerate() {
                    if !new || name.kind() != "identifier" {
                        self.expr(name, scope);
                        continue;
                    }
                    let bind = match of {
                        // A map's key; a list's place in it is a number.
                        Some(of) if at == 0 => {
                            let each = self.0.at(Expr::Each(of), scope, name);
                            Bind::Init(self.0.at(Expr::Part { of: each, at: 0 }, scope, name))
                        }
                        Some(of) => Bind::Init(self.0.at(Expr::Index(of), scope, name)),
                        None => Bind::None,
                    };
                    self.0.define(name, Kind::Variable, scope, node.end_byte() as u32, bind);
                }
            }
            "type_switch_statement" => {
                let inner = self.block(scope);
                if let Some(first) = field(node, "initializer") {
                    self.statement(first, inner);
                }
                let value = field(node, "value").map(|v| self.expr(v, inner));
                let alias = field(node, "alias").and_then(|a| match a.kind() {
                    "expression_list" => first(a),
                    _ => Some(a),
                });
                let mut written = false;
                for case in named(node) {
                    if !matches!(case.kind(), "type_case" | "default_case") {
                        continue;
                    }
                    let inner = self.block(inner);
                    let types: Vec<Node> = fields(case, "type");
                    let tys: Vec<TyId> = types.iter().map(|&t| self.ty(t, inner)).collect();
                    if let Some(name) = alias {
                        let bind = match (tys.as_slice(), value) {
                            (&[one], _) => Bind::Ann(one),
                            (_, Some(value)) => Bind::Init(value),
                            _ => Bind::None,
                        };
                        let def = self.0.def(name, Kind::Variable, inner, 0, bind);
                        let id = self.0.facts.define(def);
                        if !written {
                            self.0.write(name, Use::Def(id));
                            written = true;
                        }
                    }
                    for part in named(case) {
                        if !types.contains(&part) {
                            self.statement(part, inner);
                        }
                    }
                }
            }
            "labeled_statement" => {
                for part in named(node) {
                    if part.kind() != "label_name" {
                        self.statement(part, scope);
                    }
                }
            }
            "break_statement" | "continue_statement" | "goto_statement" => {}
            "expression_statement"
            | "statement_list"
            | "expression_list"
            | "go_statement"
            | "defer_statement"
            | "return_statement"
            | "send_statement"
            | "inc_statement"
            | "dec_statement"
            | "assignment_statement"
            | "for_clause"
            | "const_declaration"
            | "var_declaration"
            | "var_spec_list"
            | "type_declaration"
            | "ERROR" => self.children(node, scope),
            _ => {
                self.expr(node, scope);
            }
        }
    }

    /// `a, b := …`: a name already in this very block is only given a value.
    fn declared(&mut self, names: &[Node], values: &[ExprId], from: u32, scope: ScopeId) {
        for (i, &name) in names.iter().enumerate() {
            let sym = self.0.sym(name);
            if name.kind() != "identifier" || self.0.facts.by_name.contains_key(&(scope, sym)) {
                self.expr(name, scope);
                continue;
            }
            let bind = self.nth(values, i, names.len(), scope, name);
            self.0.define(name, Kind::Variable, scope, from, bind);
        }
    }

    /// The value the name `i` of `count` is given.
    fn nth(&mut self, values: &[ExprId], i: usize, count: usize, scope: ScopeId, node: Node) -> Bind {
        match (values, count) {
            (_, n) if values.len() == n => Bind::Init(values[i]),
            // `v, ok := m[k]`, `x.(T)` and `<-c` give a value and whether
            // there was one; a call gives each of its results.
            (&[one], _) => match self.0.facts.exprs[one as usize] {
                Expr::Call { .. } => Bind::Init(self.0.at(Expr::Part { of: one, at: i as u32 }, scope, node)),
                _ if i == 0 => Bind::Init(one),
                _ => Bind::None,
            },
            _ => Bind::None,
        }
    }

    // Expressions.

    fn list(&mut self, node: Node, scope: ScopeId) -> Vec<ExprId> {
        match node.kind() {
            "expression_list" => named(node).into_iter().map(|e| self.expr(e, scope)).collect(),
            _ => vec![self.expr(node, scope)],
        }
    }

    fn expr(&mut self, node: Node, scope: ScopeId) -> ExprId {
        if !self.0.enter() {
            return NONE;
        }
        let expr = self.expr_in(node, scope);
        self.0.leave();
        expr
    }

    fn expr_in(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let what = match node.kind() {
            "identifier" => {
                let text = self.0.str(node);
                if text == "_" {
                    return self.0.unknown(scope, node);
                }
                let name = self.0.sym(node);
                let expr = self.0.at(Expr::Name(name), scope, node);
                self.0.write(node, Use::Value(expr));
                return expr;
            }
            "selector_expression" => {
                let (Some(of), Some(name)) = (field(node, "operand"), field(node, "field")) else {
                    return self.0.unknown(scope, node);
                };
                let of = self.expr(of, scope);
                let called = node
                    .parent()
                    .is_some_and(|p| p.kind() == "call_expression" && field(p, "function") == Some(node));
                let sym = self.0.sym(name);
                let expr = self.0.at(
                    Expr::Member {
                        of,
                        name: sym,
                        path: false,
                        called,
                    },
                    scope,
                    name,
                );
                self.0.write(name, Use::Value(expr));
                return expr;
            }
            "call_expression" => {
                let Some(function) = field(node, "function") else {
                    return self.0.unknown(scope, node);
                };
                let mut of = self.expr(function, scope);
                if let Some(args) = field(node, "type_arguments") {
                    let args = named(args).into_iter().map(|a| self.ty(a, scope)).collect();
                    of = self.0.at(Expr::With { of, args }, scope, node);
                }
                let args: Vec<ExprId> = field(node, "arguments")
                    .map(named)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| self.expr(a, scope))
                    .collect();
                match (self.0.str(function), args.first()) {
                    // The built-in ones that give what they're given.
                    ("append" | "new" | "make" | "min" | "max", Some(&first)) => Expr::Any(vec![first]),
                    _ => Expr::Call { of, args },
                }
            }
            "composite_literal" => {
                let ty = match field(node, "type") {
                    Some(ty) => self.ty(ty, scope),
                    None => self.0.untyped(),
                };
                if let Some(body) = field(node, "body") {
                    self.literal(body, ty, scope);
                }
                Expr::Typed(ty)
            }
            "literal_value" => {
                let ty = self.0.untyped();
                self.literal(node, ty, scope);
                Expr::Unknown
            }
            "func_literal" => {
                let inner = self.block(scope);
                let (params, ret) = self.takes(node, inner, true);
                if let Some(body) = field(node, "body") {
                    self.children(body, inner);
                }
                Expr::Closure {
                    params,
                    ret,
                    body: NONE,
                    call: NONE,
                    at: 0,
                }
            }
            "index_expression" => {
                let of = field(node, "operand").map_or(NONE, |o| self.expr(o, scope));
                if let Some(index) = field(node, "index") {
                    self.expr(index, scope);
                }
                Expr::Any(vec![self.0.at(Expr::Index(of), scope, node), {
                    // `Map[int]` of a generic function is itself.
                    of
                }])
            }
            "slice_expression" | "unary_expression" | "parenthesized_expression" => {
                let all: Vec<ExprId> = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                let first = all.first().copied().unwrap_or(NONE);
                match node.child(0).map(|n| n.kind()) {
                    Some("<-") => Expr::Index(first),
                    _ => return first,
                }
            }
            "type_assertion_expression" => {
                if let Some(of) = field(node, "operand") {
                    self.expr(of, scope);
                }
                match field(node, "type") {
                    Some(ty) => Expr::Typed(self.ty(ty, scope)),
                    None => Expr::Unknown,
                }
            }
            "type_conversion_expression" => {
                let ty = field(node, "type").map(|t| self.ty(t, scope));
                if let Some(of) = field(node, "operand") {
                    self.expr(of, scope);
                }
                ty.map_or(Expr::Unknown, Expr::Typed)
            }
            "type_identifier"
            | "qualified_type"
            | "generic_type"
            | "pointer_type"
            | "slice_type"
            | "array_type"
            | "map_type"
            | "channel_type"
            | "function_type"
            | "struct_type"
            | "interface_type"
            | "implicit_length_array_type" => Expr::Typed(self.ty(node, scope)),
            "binary_expression" => {
                let all: Vec<ExprId> = named(node).into_iter().map(|e| self.expr(e, scope)).collect();
                Expr::Any(all)
            }
            "interpreted_string_literal" | "raw_string_literal" => Expr::Lit(Lit::Str),
            "int_literal" | "float_literal" | "rune_literal" | "imaginary_literal" | "iota" => Expr::Lit(Lit::Number),
            "true" | "false" => Expr::Lit(Lit::Bool),
            _ => {
                for child in named(node) {
                    self.statement(child, scope);
                }
                Expr::Unknown
            }
        };
        self.0.at(what, scope, node)
    }

    /// `{Name: x}` of a `ty`: its fields, or a list's or a map's own parts,
    /// whose type can be left out.
    fn literal(&mut self, node: Node, ty: TyId, scope: ScopeId) {
        if !self.0.enter() {
            return;
        }
        let what = &self.0.facts.tys[ty as usize];
        let (key, value) = match what {
            TyExpr::List(of) => (None, Some(*of)),
            TyExpr::Named(_, args) => (args.first().copied(), args.get(1).copied()),
            _ => (None, None),
        };
        let whole = matches!(what, TyExpr::List(_) | TyExpr::Named(..));
        let path = self.0.at(Expr::Typed(ty), scope, node);
        for part in named(node) {
            let (name, of) = if part.kind() == "keyed_element" {
                (field(part, "key"), field(part, "value"))
            } else {
                (None, Some(part))
            };
            if let Some(name) = name {
                let own = bare(name);
                if own.kind() == "identifier" && !whole {
                    let sym = self.0.sym(own);
                    self.0.write(own, Use::Field { path, name: sym });
                } else {
                    self.element(own, key, scope);
                }
            }
            if let Some(of) = of {
                self.element(bare(of), value, scope);
            }
        }
        self.0.leave();
    }

    fn element(&mut self, node: Node, ty: Option<TyId>, scope: ScopeId) {
        match ty {
            Some(ty) if node.kind() == "literal_value" => self.literal(node, ty, scope),
            _ => {
                self.expr(node, scope);
            }
        }
    }
}
