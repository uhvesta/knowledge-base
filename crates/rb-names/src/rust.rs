//! Reads a Rust file's names.

use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::read::slots;

/// How deep into nested code to read. The rest of a deeper nest, which only
/// generated code has, is left unread.
const DEEPEST: u32 = 1_500;

pub fn read(path: &str, text: &str) -> Facts {
    let mut parser = Parser::new();
    let mut facts = Facts::new(text);
    if parser.set_language(&tree_sitter_rust::LANGUAGE.into()).is_err() {
        return facts;
    }
    let Some(tree) = parser.parse(text, None) else {
        return facts;
    };
    let mut reader = Reader {
        text: text.as_bytes(),
        facts: &mut facts,
        shift: 0,
        depth: 0,
        modules: Vec::new(),
        returns: Vec::new(),
        owners: Vec::new(),
        of: String::new(),
        testing: path.starts_with("tests/") || path.contains("/tests/"),
    };
    reader.items(tree.root_node(), 0, None);
    facts
}

struct Reader<'a> {
    /// What the nodes' bytes are in: the file, or a macro's arguments.
    text: &'a [u8],
    facts: &'a mut Facts,
    /// What to add to a node's byte for the file's.
    shift: i64,
    depth: u32,
    /// The inline modules this is in.
    modules: Vec<String>,
    /// What each function around this returns early.
    returns: Vec<Vec<ExprId>>,
    /// The functions and types this is in.
    owners: Vec<String>,
    /// The trait this is part of an `impl` of.
    of: String,
    /// Whether what's here is only for tests.
    testing: bool,
}

fn named(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| !matches!(n.kind(), "line_comment" | "block_comment"))
        .collect()
}

/// Those that aren't attributes.
fn parts(node: Node) -> Vec<Node> {
    let mut all = named(node);
    all.retain(|n| n.kind() != "attribute_item");
    all
}

/// Where members go: a type's, an impl's.
type Members = std::collections::HashMap<Sym, Vec<DefId>>;

impl<'a> Reader<'a> {
    fn str(&self, node: Node) -> &'a str {
        let text = self.text;
        std::str::from_utf8(&text[node.byte_range()]).unwrap_or_default()
    }

    fn sym(&mut self, node: Node) -> Sym {
        let text = self.str(node);
        self.facts.sym(text.strip_prefix("r#").unwrap_or(text))
    }

    fn byte(&self, node: Node) -> u32 {
        (node.start_byte() as i64 + self.shift).max(0) as u32
    }

    fn write(&mut self, node: Node, what: Use) {
        let byte = self.byte(node);
        self.facts.write(byte, node.byte_range().len() as u32, what);
    }

    fn def(&mut self, node: Node, kind: Kind, scope: ScopeId, from: u32, bind: Bind) -> Def {
        let (line, col) = self.facts.place(self.byte(node));
        Def {
            name: self.sym(node),
            kind,
            line,
            col,
            scope,
            from,
            bind,
        }
    }

    fn define(&mut self, node: Node, kind: Kind, scope: ScopeId, from: u32, bind: Bind) -> DefId {
        let def = self.def(node, kind, scope, from, bind);
        let id = self.facts.define(def);
        self.write(node, Use::Def(id));
        id
    }

    fn member(&mut self, node: Node, kind: Kind, scope: ScopeId, bind: Bind, members: &mut Members) -> DefId {
        let def = self.def(node, kind, scope, 0, bind);
        let name = def.name;
        let id = self.facts.hold(def);
        members.entry(name).or_default().push(id);
        self.write(node, Use::Def(id));
        id
    }

    fn expr(&mut self, expr: Expr, scope: ScopeId, node: Node) -> ExprId {
        let byte = self.byte(node);
        self.facts.expr(expr, scope, byte)
    }

    /// Lists a definition in the file's outline. `node` is all of it.
    fn list(&mut self, def: DefId, node: Node) {
        let end = (node.end_byte() as i64 + self.shift - 1).max(0) as u32;
        let end = self.facts.place(end).0;
        self.facts.items.push(Item {
            def,
            end,
            owners: self.owners.clone(),
            of: self.of.clone(),
            test: self.testing || self.is_marked(node, |a| a.contains("test") && !a.contains("not(test")),
            word: match node.kind() {
                "function_signature_item" => "declaration",
                "static_item" => "static",
                "macro_definition" => "function",
                _ => "",
            },
        });
    }

    /// Whether an attribute right above an item is one of these.
    fn is_marked(&self, node: Node, is: impl Fn(&str) -> bool) -> bool {
        let mut before = node.prev_named_sibling();
        while let Some(at) = before {
            match at.kind() {
                "attribute_item" if is(self.str(at)) => return true,
                "attribute_item" | "line_comment" | "block_comment" => before = at.prev_named_sibling(),
                _ => return false,
            }
        }
        false
    }

    fn items(&mut self, node: Node, scope: ScopeId, mut members: Option<&mut Members>) {
        for item in named(node) {
            self.item(item, scope, members.as_deref_mut());
        }
    }

    /// Reads an item. Says whether it was one.
    fn item(&mut self, node: Node, scope: ScopeId, members: Option<&mut Members>) -> bool {
        match node.kind() {
            "function_item" | "function_signature_item" => self.function(node, scope, members),
            "struct_item" | "union_item" => {
                let (inner, generics) = self.generics(node, scope);
                let mut fields = Members::new();
                if let Some(body) = node.child_by_field_name("body") {
                    self.fields(body, inner, &mut fields);
                }
                self.type_decl(node, Kind::Struct, scope, generics, fields, Vec::new(), NONE);
            }
            "enum_item" => self.enumeration(node, scope),
            "trait_item" => {
                let id = self.type_decl(
                    node,
                    Kind::Interface,
                    scope,
                    Vec::new(),
                    Members::new(),
                    Vec::new(),
                    NONE,
                );
                let Some(id) = id else { return true };
                let (outer, generics) = self.generics(node, scope);
                let inner = self.facts.scope(outer, ScopeKind::Trait(id));
                let bases = match node.child_by_field_name("bounds") {
                    Some(bounds) => self.tys(bounds, inner),
                    None => Vec::new(),
                };
                let mut all = Members::new();
                if let Some(body) = node.child_by_field_name("body") {
                    let name = node.child_by_field_name("name").map(|n| self.str(n).to_string());
                    self.owners.push(name.unwrap_or_default());
                    self.items(body, inner, Some(&mut all));
                    self.owners.pop();
                }
                let decl = &mut self.facts.types[id as usize];
                decl.generics = generics;
                decl.bases = bases;
                decl.members = all;
            }
            "impl_item" => {
                let (outer, generics) = self.generics(node, scope);
                let at = self.facts.impls.len() as u32;
                self.facts.impls.push(Impl {
                    target: NONE,
                    of_trait: NONE,
                    generics,
                    members: Members::new(),
                    scope: outer,
                });
                let inner = self.facts.scope(outer, ScopeKind::Impl(at));
                let target = node.child_by_field_name("type").map(|t| self.ty(t, outer));
                let of_trait = node.child_by_field_name("trait").map(|t| self.ty(t, inner));
                self.facts.impls[at as usize].target = target.unwrap_or(NONE);
                self.facts.impls[at as usize].of_trait = of_trait.unwrap_or(NONE);
                let mut all = Members::new();
                if let Some(body) = node.child_by_field_name("body") {
                    let target = node.child_by_field_name("type").map(|t| self.bare(t).to_string());
                    self.owners.push(target.unwrap_or_default());
                    let of = node.child_by_field_name("trait").map(|t| self.str(t).to_string());
                    let was = std::mem::replace(&mut self.of, of.unwrap_or_default());
                    self.items(body, inner, Some(&mut all));
                    self.of = was;
                    self.owners.pop();
                }
                self.facts.impls[at as usize].members = all;
            }
            "type_item" | "associated_type" => {
                let (inner, generics) = self.generics(node, scope);
                let alias = node.child_by_field_name("type").map(|t| self.ty(t, inner));
                if let Some(bounds) = node.child_by_field_name("bounds") {
                    self.tys(bounds, inner);
                }
                let held = members.is_some();
                let id = self.type_decl(
                    node,
                    Kind::Alias,
                    scope,
                    generics,
                    Members::new(),
                    Vec::new(),
                    alias.unwrap_or(NONE),
                );
                if let (Some(members), Some(id), true) = (members, id, held) {
                    let def = self.facts.types[id as usize].def;
                    let name = self.facts.defs[def as usize].name;
                    members.entry(name).or_default().push(def);
                }
            }
            "const_item" | "static_item" => {
                let ty = node.child_by_field_name("type").map(|t| self.ty(t, scope));
                if let Some(value) = node.child_by_field_name("value") {
                    self.value(value, scope);
                }
                let bind = ty.map_or(Bind::None, Bind::Ann);
                if let Some(name) = node.child_by_field_name("name") {
                    let def = match members {
                        Some(members) => self.member(name, Kind::Const, scope, bind, members),
                        None => self.define(name, Kind::Const, scope, 0, bind),
                    };
                    if self.owners.is_empty() {
                        self.list(def, node);
                    }
                }
            }
            "mod_item" => {
                let Some(name) = node.child_by_field_name("name") else {
                    return true;
                };
                match node.child_by_field_name("body") {
                    Some(body) => {
                        let inner = self.facts.scope(scope, ScopeKind::Module);
                        self.define(name, Kind::Module, scope, 0, Bind::Scope(inner));
                        self.modules.push(self.str(name).to_string());
                        let was = self.testing;
                        self.testing |= self.is_marked(node, |a| a.contains("cfg(") && a.contains("test"));
                        self.items(body, inner, None);
                        self.testing = was;
                        self.modules.pop();
                    }
                    None => {
                        let id = self.define(name, Kind::Module, scope, 0, Bind::File);
                        let path = self.path_attribute(node);
                        self.facts.files.push((id, self.modules.clone(), path));
                        self.list(id, node);
                        if self.testing || self.is_marked(node, |a| a.contains("cfg(") && a.contains("test")) {
                            self.facts.tests.push(id);
                        }
                    }
                }
            }
            "macro_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let def = self.define(name, Kind::Macro, scope, 0, Bind::None);
                    self.list(def, node);
                }
            }
            "use_declaration" => {
                if let Some(tree) = node.child_by_field_name("argument") {
                    self.import(tree, None, scope);
                }
            }
            "extern_crate_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let sym = self.sym(name);
                    let of = self.expr(Expr::Name(sym), 0, name);
                    self.write(name, Use::Either(of));
                }
            }
            "foreign_mod_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.items(body, scope, None);
                }
            }
            "attribute_item" | "inner_attribute_item" => self.attribute(node, scope),
            "line_comment" | "block_comment" | "empty_statement" => {}
            "macro_invocation" if self.depth == 0 => {
                if !self.actions(node, scope) && !self.items_in_macro(node, scope) {
                    self.value(node, scope);
                }
            }
            "expression_statement" if self.depth == 0 => match named(node).first() {
                Some(&n) if n.kind() == "macro_invocation" => {
                    self.item(n, scope, None);
                }
                _ => {
                    self.value(node, scope);
                }
            },
            _ => return false,
        }
        true
    }

    /// The paths an attribute gives: `#[arg(value_parser = parse_lines)]`.
    fn attribute(&mut self, node: Node, scope: ScopeId) {
        let text = self.str(node);
        if !text.contains('=') && !text.contains("::") {
            return;
        }
        let mut at = 0;
        while let Some(sign) = text[at..].find('=').map(|i| at + i + 1) {
            let rest = &text[sign..];
            let start = sign + rest.len() - rest.trim_start().len();
            let part = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
            let end = text[start..].find(|c| !part(c)).map_or(text.len(), |i| start + i);
            self.tokens(&text[start..end], node.start_byte() + start, scope);
            at = end.max(sign);
        }
    }

    /// GPUI's `actions!(review, [Send, Dismiss])`, which makes a type of each.
    fn actions(&mut self, node: Node, scope: ScopeId) -> bool {
        let is = node
            .child_by_field_name("macro")
            .is_some_and(|m| self.str(m).ends_with("actions"));
        let Some(list) = named(node)
            .into_iter()
            .find(|n| is && n.kind() == "token_tree")
            .and_then(|t| named(t).into_iter().rfind(|n| n.kind() == "token_tree"))
        else {
            return false;
        };
        for name in named(list).into_iter().filter(|n| n.kind() == "identifier") {
            let id = self.facts.types.len() as TypeId;
            self.facts.types.push(TypeDecl {
                given: Default::default(),
                def: NONE,
                generics: Vec::new(),
                members: Members::new(),
                bases: Vec::new(),
                alias: NONE,
                of: NONE,
            });
            let def = self.define(name, Kind::Struct, scope, 0, Bind::Type(id));
            self.facts.types[id as usize].def = def;
        }
        true
    }

    /// What a macro around whole items declares, as `thread_local!` does.
    fn items_in_macro(&mut self, node: Node, scope: ScopeId) -> bool {
        let Some(tree) = named(node).into_iter().find(|n| n.kind() == "token_tree") else {
            return false;
        };
        if tree.byte_range().len() <= 2 {
            return false;
        }
        let inside = tree.start_byte() + 1..tree.end_byte() - 1;
        let Ok(text) = std::str::from_utf8(&self.text[inside.clone()]) else {
            return false;
        };
        let mut parser = Parser::new();
        if parser.set_language(&tree_sitter_rust::LANGUAGE.into()).is_err() {
            return false;
        }
        let whole = format!("{};", text.trim_end().trim_end_matches(';'));
        let Some(tree) = parser.parse(&whole, None).filter(|t| !t.root_node().has_error()) else {
            return false;
        };
        let all = named(tree.root_node());
        if all.is_empty()
            || !all
                .iter()
                .all(|n| n.kind().ends_with("_item") || n.kind() == "empty_statement")
        {
            return false;
        }
        let local = node
            .child_by_field_name("macro")
            .is_some_and(|m| self.str(m).ends_with("thread_local"));
        let had = self.facts.defs.len();
        let shift = self.shift + inside.start as i64;
        let mut inner = Reader {
            text: whole.as_bytes(),
            facts: self.facts,
            shift,
            depth: 0,
            modules: self.modules.clone(),
            returns: Vec::new(),
            owners: self.owners.clone(),
            of: String::new(),
            testing: self.testing,
        };
        inner.items(tree.root_node(), scope, None);
        if local {
            // Each is a `LocalKey` of the type it's written with.
            for d in had..self.facts.defs.len() {
                if let Bind::Ann(ty) = self.facts.defs[d].bind
                    && self.facts.defs[d].kind == Kind::Const
                {
                    let name = self.facts.sym("LocalKey");
                    let path = self.facts.expr(Expr::Name(name), 0, 0);
                    let key = self.facts.ty(TyExpr::Path { path, args: vec![ty] });
                    self.facts.defs[d].bind = Bind::Ann(key);
                }
            }
        }
        true
    }

    /// `#[path = "x.rs"]` above a module.
    fn path_attribute(&self, node: Node) -> Option<String> {
        let mut before = node.prev_named_sibling();
        while let Some(at) = before.filter(|n| n.kind() == "attribute_item") {
            let text = self.str(at);
            if let Some((_, rest)) = text.split_once("path") {
                let mut quoted = rest.split('"');
                quoted.next();
                return quoted.next().map(String::from);
            }
            before = at.prev_named_sibling();
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn type_decl(
        &mut self,
        node: Node,
        kind: Kind,
        scope: ScopeId,
        generics: Vec<Sym>,
        members: Members,
        bases: Vec<TyId>,
        alias: TyId,
    ) -> Option<TypeId> {
        let name = node.child_by_field_name("name")?;
        let id = self.facts.types.len() as TypeId;
        self.facts.types.push(TypeDecl {
            given: Default::default(),
            def: NONE,
            generics,
            members,
            bases,
            alias,
            of: NONE,
        });
        // An associated type is its impl's alone, not a name of the block.
        let inside = matches!(
            self.facts.scopes[scope as usize].kind,
            ScopeKind::Impl(_) | ScopeKind::Trait(_)
        );
        let def = if inside {
            let def = self.def(name, kind, scope, 0, Bind::Type(id));
            let def = self.facts.hold(def);
            self.write(name, Use::Def(def));
            def
        } else {
            self.define(name, kind, scope, 0, Bind::Type(id))
        };
        self.facts.types[id as usize].def = def;
        if !inside {
            self.list(def, node);
        }
        Some(id)
    }

    /// A type's own name: `Store` of `&store::Store<T>`.
    fn bare(&self, node: Node) -> &'a str {
        let inner = node
            .child_by_field_name("type")
            .or_else(|| node.child_by_field_name("name"));
        match inner {
            Some(inner) => self.bare(inner),
            None => self.str(node),
        }
    }

    fn enumeration(&mut self, node: Node, scope: ScopeId) {
        let Some(id) = self.type_decl(node, Kind::Enum, scope, Vec::new(), Members::new(), Vec::new(), NONE) else {
            return;
        };
        let (inner, generics) = self.generics(node, scope);
        let mut variants = Members::new();
        for variant in node.child_by_field_name("body").map(named).unwrap_or_default() {
            if variant.kind() == "attribute_item" {
                self.attribute(variant, inner);
            }
            let Some(name) = variant
                .child_by_field_name("name")
                .filter(|_| variant.kind() == "enum_variant")
            else {
                continue;
            };
            let mut fields = Members::new();
            if let Some(body) = variant.child_by_field_name("body") {
                self.fields(body, inner, &mut fields);
            }
            if let Some(value) = variant.child_by_field_name("value") {
                self.value(value, inner);
            }
            let own = self.facts.types.len() as TypeId;
            self.facts.types.push(TypeDecl {
                given: Default::default(),
                def: NONE,
                generics: generics.clone(),
                members: fields,
                bases: Vec::new(),
                alias: NONE,
                of: id,
            });
            let def = self.member(name, Kind::Variant, scope, Bind::Type(own), &mut variants);
            self.facts.types[own as usize].def = def;
        }
        let decl = &mut self.facts.types[id as usize];
        decl.generics = generics;
        decl.members = variants;
    }

    fn fields(&mut self, body: Node, scope: ScopeId, into: &mut Members) {
        if body.kind() == "ordered_field_declaration_list" {
            let mut at = 0;
            for ty in named(body) {
                if ty.kind() == "attribute_item" {
                    self.attribute(ty, scope);
                }
                if matches!(ty.kind(), "visibility_modifier" | "attribute_item") {
                    continue;
                }
                let (line, col) = self.facts.place(self.byte(ty));
                let bind = Bind::Ann(self.ty(ty, scope));
                let name = self.facts.sym(&at.to_string());
                let id = self.facts.hold(Def {
                    name,
                    kind: Kind::Field,
                    line,
                    col,
                    scope,
                    from: 0,
                    bind,
                });
                into.entry(name).or_default().push(id);
                at += 1;
            }
            return;
        }
        for field in named(body) {
            if field.kind() == "attribute_item" {
                self.attribute(field, scope);
            }
            if let Some(name) = field
                .child_by_field_name("name")
                .filter(|_| field.kind() == "field_declaration")
            {
                let ty = field.child_by_field_name("type").map(|t| self.ty(t, scope));
                self.member(name, Kind::Field, scope, ty.map_or(Bind::None, Bind::Ann), into);
            }
        }
    }

    /// The scope an item's type parameters are seen in, and their names.
    fn generics(&mut self, node: Node, scope: ScopeId) -> (ScopeId, Vec<Sym>) {
        let clause = {
            let mut cursor = node.walk();
            node.named_children(&mut cursor).find(|n| n.kind() == "where_clause")
        };
        let list = node.child_by_field_name("type_parameters");
        if list.is_none() && clause.is_none() {
            return (scope, Vec::new());
        }
        let inner = self.facts.scope(scope, ScopeKind::Block);
        let mut names = Vec::new();
        let mut held = Vec::new();
        for param in list.map(named).unwrap_or_default() {
            let Some(name) = param.child_by_field_name("name") else {
                continue;
            };
            match param.kind() {
                "type_parameter" => {
                    let id = self.define(name, Kind::TypeParam, inner, 0, Bind::None);
                    names.push(self.facts.defs[id as usize].name);
                    held.push((id, param));
                }
                "const_parameter" => {
                    let ty = param.child_by_field_name("type").map(|t| self.ty(t, scope));
                    self.define(name, Kind::Const, inner, 0, ty.map_or(Bind::None, Bind::Ann));
                    names.push(self.sym(name));
                }
                _ => {}
            }
        }
        for (id, param) in held {
            let mut bounds = Vec::new();
            if let Some(b) = param.child_by_field_name("bounds") {
                bounds.extend(self.tys(b, inner));
            }
            if let Some(d) = param.child_by_field_name("default_type") {
                self.ty(d, inner);
            }
            let bounds = self.facts.ty(TyExpr::Bounds(bounds));
            self.facts.defs[id as usize].bind = Bind::Bounds(bounds);
        }
        for predicate in clause.map(named).unwrap_or_default() {
            let left = predicate.child_by_field_name("left");
            let more = match predicate.child_by_field_name("bounds") {
                Some(b) => self.tys(b, inner),
                None => Vec::new(),
            };
            let Some(left) = left else { continue };
            self.ty(left, inner);
            let name = self.sym(left);
            let of = self.facts.by_name.get(&(inner, name)).and_then(|d| d.first().copied());
            if let Some(Bind::Bounds(ty)) = of.map(|d| self.facts.defs[d as usize].bind)
                && let TyExpr::Bounds(all) = &mut self.facts.tys[ty as usize]
            {
                all.extend(more);
            }
        }
        (inner, names)
    }

    fn function(&mut self, node: Node, scope: ScopeId, members: Option<&mut Members>) {
        let at = self.facts.fns.len() as u32;
        self.facts.fns.push(Func {
            getter: false,
            names: Vec::new(),
            ret: NONE,
            ..Func::default()
        });
        if let Some(name) = node.child_by_field_name("name") {
            let def = match members {
                Some(members) => self.member(name, Kind::Function, scope, Bind::Func(at), members),
                None => self.define(name, Kind::Function, scope, 0, Bind::Func(at)),
            };
            self.list(def, node);
        }
        let (outer, generics) = self.generics(node, scope);
        let inner = self.facts.scope(outer, ScopeKind::Block);
        let mut params = Vec::new();
        for param in node.child_by_field_name("parameters").map(named).unwrap_or_default() {
            match param.kind() {
                "parameter" => {
                    let ty = param.child_by_field_name("type").map_or(NONE, |t| self.ty(t, outer));
                    params.push(ty);
                    if let Some(pattern) = param.child_by_field_name("pattern") {
                        let of = self.expr(Expr::Typed(ty), inner, pattern);
                        self.pattern(pattern, inner, of, 0, Kind::Param);
                    }
                }
                "self_parameter" => {
                    if let Some(ty) = named(param)
                        .into_iter()
                        .find(|n| n.kind() != "self" && n.kind() != "lifetime" && n.kind() != "mutable_specifier")
                    {
                        self.ty(ty, outer);
                    }
                }
                _ => {}
            }
        }
        let mut ret = node
            .child_by_field_name("return_type")
            .map_or(NONE, |t| self.ty(t, outer));
        if ret == NONE {
            let unit = self.expr(Expr::Lit(Lit::Unit), scope, node);
            ret = self.facts.ty(TyExpr::Path {
                path: unit,
                args: Vec::new(),
            });
        }
        let func = &mut self.facts.fns[at as usize];
        func.params = params;
        func.ret = ret;
        func.generics = generics;
        if let Some(body) = node.child_by_field_name("body") {
            let depth = std::mem::replace(&mut self.depth, 1);
            self.returns.push(Vec::new());
            let name = node.child_by_field_name("name").map(|n| self.str(n).to_string());
            self.owners.push(name.unwrap_or_default());
            self.block(body, inner);
            self.owners.pop();
            self.returns.pop();
            self.depth = depth;
        }
    }

    /// Reads a tree in a `use`, whose names are under `of`.
    fn import(&mut self, node: Node, of: Option<ExprId>, scope: ScopeId) {
        match node.kind() {
            "use_list" => {
                for part in named(node) {
                    self.import(part, of, scope);
                }
            }
            "scoped_use_list" => {
                let of = match node.child_by_field_name("path") {
                    Some(path) => Some(self.use_path(path, of, scope)),
                    None => of,
                };
                if let Some(list) = node.child_by_field_name("list") {
                    self.import(list, of, scope);
                }
            }
            "use_wildcard" => {
                let path = match named(node).first() {
                    Some(&path) => self.use_path(path, of, scope),
                    None => match of {
                        Some(of) => of,
                        None => return,
                    },
                };
                let at = self.facts.imports.len() as u32;
                self.facts.imports.push(Import { path, glob: true });
                self.facts.globs.push((scope, at));
            }
            "use_as_clause" => {
                let (Some(path), Some(alias)) = (node.child_by_field_name("path"), node.child_by_field_name("alias"))
                else {
                    return;
                };
                let path = self.use_path(path, of, scope);
                self.bring(alias, path, scope, true);
            }
            "self" => {
                if let Some(of) = of {
                    self.write(node, Use::Either(of));
                    // `use a::b::{self}`: `b`.
                    if let Expr::Member { name, .. } | Expr::Name(name) = self.facts.exprs[of as usize] {
                        let (line, col) = self.facts.place(self.byte(node));
                        let at = self.facts.imports.len() as u32;
                        self.facts.imports.push(Import { path: of, glob: false });
                        self.facts.define(Def {
                            name,
                            kind: Kind::Import,
                            line,
                            col,
                            scope,
                            from: 0,
                            bind: Bind::Import(at),
                        });
                    }
                }
            }
            _ => {
                let path = self.use_path(node, of, scope);
                let last = node.child_by_field_name("name").unwrap_or(node);
                if matches!(last.kind(), "identifier" | "type_identifier") {
                    self.bring(last, path, scope, false);
                }
            }
        }
    }

    fn bring(&mut self, name: Node, path: ExprId, scope: ScopeId, written: bool) {
        let at = self.facts.imports.len() as u32;
        self.facts.imports.push(Import { path, glob: false });
        let def = self.def(name, Kind::Import, scope, 0, Bind::Import(at));
        self.facts.define(def);
        if written {
            self.write(name, Use::Either(path));
        }
    }

    /// A path in a `use`, whose first name is a crate's or one of the scope's.
    fn use_path(&mut self, node: Node, of: Option<ExprId>, scope: ScopeId) -> ExprId {
        match node.kind() {
            "scoped_identifier" => {
                let of = match node.child_by_field_name("path") {
                    Some(path) => Some(self.use_path(path, of, scope)),
                    None => of,
                };
                match node.child_by_field_name("name") {
                    Some(name) => self.use_path(name, of, scope),
                    None => self.expr(Expr::Unknown, scope, node),
                }
            }
            "crate" => self.expr(Expr::Crate, scope, node),
            "self" => match of {
                Some(of) => of,
                None => self.expr(Expr::Up(0), scope, node),
            },
            "super" => self.up(of, scope, node),
            _ => {
                let name = self.sym(node);
                let expr = match of {
                    Some(of) => Expr::Member {
                        of,
                        name,
                        path: true,
                        called: false,
                    },
                    None => Expr::Name(name),
                };
                let id = self.expr(expr, scope, node);
                self.write(node, Use::Either(id));
                id
            }
        }
    }

    fn up(&mut self, of: Option<ExprId>, scope: ScopeId, node: Node) -> ExprId {
        let more = match of.map(|of| &self.facts.exprs[of as usize]) {
            Some(Expr::Up(n)) => *n,
            _ => 0,
        };
        self.expr(Expr::Up(more + 1), scope, node)
    }

    /// A path to a value, a type or a module, with what each part of it is.
    fn path(&mut self, node: Node, scope: ScopeId, what: fn(ExprId) -> Use) -> ExprId {
        match node.kind() {
            "scoped_identifier" | "scoped_type_identifier" => {
                let of = node.child_by_field_name("path").map(|p| self.path(p, scope, Use::Type));
                let Some(name) = node.child_by_field_name("name") else {
                    return self.expr(Expr::Unknown, scope, node);
                };
                if name.kind() == "super" {
                    return self.up(of, scope, name);
                }
                let sym = self.sym(name);
                let expr = match of {
                    Some(of) => Expr::Member {
                        of,
                        name: sym,
                        path: true,
                        called: false,
                    },
                    None => Expr::Name(sym),
                };
                let id = self.expr(expr, scope, name);
                self.write(name, what(id));
                id
            }
            "crate" => self.expr(Expr::Crate, scope, node),
            "self" => self.expr(Expr::Up(0), scope, node),
            "super" => self.up(None, scope, node),
            "identifier" | "type_identifier" | "shorthand_field_identifier" => {
                let name = self.sym(node);
                if self.facts.str(name) == "Self" {
                    return self.expr(Expr::SelfType, scope, node);
                }
                let id = self.expr(Expr::Name(name), scope, node);
                self.write(node, what(id));
                id
            }
            "generic_type" | "generic_type_with_turbofish" | "generic_function" => {
                let of = node
                    .child_by_field_name("type")
                    .or_else(|| node.child_by_field_name("function"))
                    .map(|t| self.path(t, scope, what));
                let args = node
                    .child_by_field_name("type_arguments")
                    .map(|a| self.tys(a, scope))
                    .unwrap_or_default();
                match of {
                    Some(of) => self.expr(Expr::With { of, args }, scope, node),
                    None => self.expr(Expr::Unknown, scope, node),
                }
            }
            "bracketed_type" => {
                // `<T as Trait>::NAME`, and `<T>::name`.
                let inner = parts(node).first().copied();
                let ty = match inner {
                    Some(q) if q.kind() == "qualified_type" => {
                        let ty = q.child_by_field_name("type").map(|t| self.ty(t, scope));
                        let alias = q.child_by_field_name("alias").map(|t| self.ty(t, scope));
                        let both: Vec<TyId> = ty.into_iter().chain(alias).collect();
                        self.facts.ty(TyExpr::Any(both))
                    }
                    Some(t) => self.ty(t, scope),
                    None => NONE,
                };
                self.expr(Expr::Typed(ty), scope, node)
            }
            _ => {
                let ty = self.ty(node, scope);
                self.expr(Expr::Typed(ty), scope, node)
            }
        }
    }

    fn tys(&mut self, node: Node, scope: ScopeId) -> Vec<TyId> {
        parts(node)
            .into_iter()
            .filter(|n| !matches!(n.kind(), "lifetime" | "removed_trait_bound"))
            .map(|n| match n.kind() {
                "type_binding" => {
                    if let Some(ty) = n.child_by_field_name("type") {
                        // `Iterator<Item = T>` counts as `Iterator<T>`.
                        self.ty(ty, scope)
                    } else {
                        NONE
                    }
                }
                _ => self.ty(n, scope),
            })
            .collect()
    }

    fn ty(&mut self, node: Node, scope: ScopeId) -> TyId {
        if self.depth > DEEPEST {
            return NONE;
        }
        self.depth += 1;
        let ty = self.ty_in(node, scope);
        self.depth -= 1;
        self.facts.ty(ty)
    }

    fn ty_in(&mut self, node: Node, scope: ScopeId) -> TyExpr {
        match node.kind() {
            "type_identifier" | "scoped_type_identifier" | "identifier" | "scoped_identifier" | "primitive_type" => {
                let path = if node.kind() == "primitive_type" {
                    let name = self.sym(node);
                    self.expr(Expr::Name(name), scope, node)
                } else {
                    self.path(node, scope, Use::Type)
                };
                TyExpr::Path { path, args: Vec::new() }
            }
            "generic_type" => {
                let Some(of) = node.child_by_field_name("type") else {
                    return TyExpr::Unknown;
                };
                let path = self.path(of, scope, Use::Type);
                let args = node
                    .child_by_field_name("type_arguments")
                    .map(|a| self.tys(a, scope))
                    .unwrap_or_default();
                TyExpr::Path { path, args }
            }
            "reference_type" | "pointer_type" => match node.child_by_field_name("type") {
                Some(of) => TyExpr::Any(vec![self.ty(of, scope)]),
                None => TyExpr::Unknown,
            },
            "tuple_type" => TyExpr::Tuple(self.tys(node, scope)),
            "unit_type" => TyExpr::Tuple(Vec::new()),
            "array_type" => {
                if let Some(len) = node.child_by_field_name("length") {
                    self.value(len, scope);
                }
                match node.child_by_field_name("element") {
                    Some(of) => TyExpr::List(self.ty(of, scope)),
                    None => TyExpr::Unknown,
                }
            }
            "function_type" => {
                if let Some(of) = node.child_by_field_name("trait") {
                    self.ty(of, scope);
                }
                let params = node
                    .child_by_field_name("parameters")
                    .map(parts)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| {
                        let p = p
                            .child_by_field_name("type")
                            .filter(|_| p.kind() == "parameter")
                            .unwrap_or(p);
                        self.ty(p, scope)
                    })
                    .collect();
                let ret = node
                    .child_by_field_name("return_type")
                    .map_or(NONE, |t| self.ty(t, scope));
                TyExpr::Fn { params, ret }
            }
            "abstract_type" | "dynamic_type" => match node.child_by_field_name("trait") {
                Some(of) => TyExpr::Bounds(vec![self.ty(of, scope)]),
                None => TyExpr::Unknown,
            },
            "bounded_type" | "trait_bounds" => TyExpr::Bounds(self.tys(node, scope)),
            "higher_ranked_trait_bound" => match node.child_by_field_name("type") {
                Some(of) => TyExpr::Any(vec![self.ty(of, scope)]),
                None => TyExpr::Unknown,
            },
            "macro_invocation" => {
                self.value(node, scope);
                TyExpr::Unknown
            }
            "block" | "const_block" => {
                self.value(node, scope);
                TyExpr::Unknown
            }
            _ => TyExpr::Unknown,
        }
    }

    /// Reads a block's statements; its value is its last expression's.
    fn block(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let inner = self.facts.scope(scope, ScopeKind::Block);
        let all = named(node);
        let mut last = NONE;
        let items: Vec<bool> = all.iter().map(|n| self.item(*n, inner, None)).collect();
        for (n, item) in all.iter().zip(items) {
            if item {
                last = NONE;
                continue;
            }
            match n.kind() {
                "let_declaration" => {
                    self.binding(*n, inner);
                    last = NONE;
                }
                "expression_statement" => {
                    let open = !self.str(*n).ends_with(';');
                    let value = parts(*n).first().map(|v| self.value(*v, inner));
                    last = value.filter(|_| open).unwrap_or(NONE);
                }
                "label" => {}
                _ => last = self.value(*n, inner),
            }
        }
        if last == NONE {
            self.expr(Expr::Unknown, inner, node)
        } else {
            last
        }
    }

    fn binding(&mut self, node: Node, scope: ScopeId) {
        let ty = node.child_by_field_name("type").map(|t| self.ty(t, scope));
        let value = node.child_by_field_name("value").map(|v| self.value(v, scope));
        if let Some(other) = node.child_by_field_name("alternative") {
            self.value(other, scope);
        }
        let of = match (ty, value) {
            (Some(ty), Some(value)) => {
                let typed = self.expr(Expr::Typed(ty), scope, node);
                Expr::Any(vec![typed, value])
            }
            (Some(ty), None) => Expr::Typed(ty),
            (None, Some(value)) => Expr::Any(vec![value]),
            (None, None) => Expr::Unknown,
        };
        let of = self.expr(of, scope, node);
        if let Some(pattern) = node.child_by_field_name("pattern") {
            let from = (node.end_byte() as i64 + self.shift).max(0) as u32;
            self.pattern(pattern, scope, of, from, Kind::Variable);
        }
    }

    /// Reads the names a pattern binds, out of `of`, seen from `from`.
    fn pattern(&mut self, node: Node, scope: ScopeId, of: ExprId, from: u32, kind: Kind) {
        if self.depth > DEEPEST {
            return;
        }
        self.depth += 1;
        self.pattern_in(node, scope, of, from, kind);
        self.depth -= 1;
    }

    fn pattern_in(&mut self, node: Node, scope: ScopeId, of: ExprId, from: u32, kind: Kind) {
        match node.kind() {
            "identifier" | "shorthand_field_identifier" => {
                let first = self.str(node).chars().next();
                if first.is_some_and(char::is_uppercase) {
                    // `None`, or a constant: a pattern binds nothing by a
                    // name like that.
                    self.path(node, scope, Use::Value);
                    return;
                }
                let name = self.sym(node);
                // `a | b` binds each name once.
                let had = self.facts.by_name.get(&(scope, name)).and_then(|d| d.last().copied());
                if let Some(had) = had
                    && self.facts.defs[had as usize].from == from
                    && matches!(self.facts.defs[had as usize].kind, Kind::Variable | Kind::Param)
                    && node_in_or(node)
                {
                    self.write(node, Use::Def(had));
                    return;
                }
                self.define(node, kind, scope, from, Bind::Init(of));
            }
            "scoped_identifier" => {
                self.path(node, scope, Use::Value);
            }
            "mut_pattern" | "ref_pattern" | "reference_pattern" | "match_pattern" | "parenthesized_pattern" => {
                if let Some(guard) = node.child_by_field_name("condition") {
                    for part in parts(node).into_iter().filter(|n| n.id() != guard.id()) {
                        self.pattern(part, scope, of, from, kind);
                    }
                    self.value(guard, scope);
                    return;
                }
                for part in parts(node).into_iter().filter(|n| n.kind() != "mutable_specifier") {
                    self.pattern(part, scope, of, from, kind);
                }
            }
            "or_pattern" => {
                for part in parts(node) {
                    self.pattern(part, scope, of, from, kind);
                }
            }
            "captured_pattern" => {
                for part in parts(node) {
                    self.pattern(part, scope, of, from, kind);
                }
            }
            "tuple_pattern" => {
                for (at, part) in slots(node) {
                    let part_of = self.expr(Expr::Part { of, at }, scope, part);
                    self.pattern(part, scope, part_of, from, kind);
                }
            }
            "slice_pattern" => {
                let each = self.expr(Expr::Each(of), scope, node);
                for part in parts(node) {
                    let whole = part.kind() == "captured_pattern";
                    self.pattern(part, scope, if whole { of } else { each }, from, kind);
                }
            }
            "tuple_struct_pattern" => {
                let Some(ty) = node.child_by_field_name("type") else {
                    return;
                };
                let path = self.path(ty, scope, Use::Value);
                for (at, part) in slots(node) {
                    let part_of = self.expr(Expr::Payload { path, of, at }, scope, part);
                    self.pattern(part, scope, part_of, from, kind);
                }
            }
            "struct_pattern" => {
                let Some(ty) = node.child_by_field_name("type") else {
                    return;
                };
                let path = self.path(ty, scope, Use::Type);
                for field in parts(node).into_iter().filter(|n| n.kind() == "field_pattern") {
                    let Some(name) = field.child_by_field_name("name") else {
                        continue;
                    };
                    let sym = self.sym(name);
                    let part_of = self.expr(Expr::PayloadField { path, of, name: sym }, scope, field);
                    match field.child_by_field_name("pattern") {
                        Some(pattern) => {
                            self.write(name, Use::Field { path, name: sym });
                            self.pattern(pattern, scope, part_of, from, kind);
                        }
                        None => self.pattern(name, scope, part_of, from, kind),
                    }
                }
            }
            "range_pattern" | "const_block" => {
                for part in parts(node) {
                    self.value(part, scope);
                }
            }
            "macro_invocation" => {
                self.value(node, scope);
            }
            "generic_pattern" => {
                self.path(node, scope, Use::Value);
            }
            _ => {}
        }
    }

    fn value(&mut self, node: Node, scope: ScopeId) -> ExprId {
        if self.depth > DEEPEST {
            return self.expr(Expr::Unknown, scope, node);
        }
        self.depth += 1;
        let id = self.value_in(node, scope);
        self.depth -= 1;
        id
    }

    /// Reads everything in a node whose own value isn't known.
    fn rest(&mut self, node: Node, scope: ScopeId) -> ExprId {
        for part in parts(node) {
            self.value(part, scope);
        }
        self.expr(Expr::Unknown, scope, node)
    }

    fn value_in(&mut self, node: Node, scope: ScopeId) -> ExprId {
        match node.kind() {
            "identifier" | "scoped_identifier" | "generic_function" if node.kind() != "generic_function" => {
                self.path(node, scope, Use::Value)
            }
            "generic_function" => {
                let of = node.child_by_field_name("function").map(|f| self.value(f, scope));
                let args = node
                    .child_by_field_name("type_arguments")
                    .map(|a| self.tys(a, scope))
                    .unwrap_or_default();
                match of {
                    Some(of) => self.expr(Expr::With { of, args }, scope, node),
                    None => self.expr(Expr::Unknown, scope, node),
                }
            }
            "self" => self.expr(Expr::SelfValue, scope, node),
            "crate" | "super" => self.path(node, scope, Use::Value),
            "field_expression" => {
                let of = node.child_by_field_name("value").map(|v| self.value(v, scope));
                let Some(field) = node.child_by_field_name("field") else {
                    return self.expr(Expr::Unknown, scope, node);
                };
                let name = self.sym(field);
                let of = of.unwrap_or(NONE);
                let id = self.expr(
                    Expr::Member {
                        of,
                        name,
                        path: false,
                        called: false,
                    },
                    scope,
                    field,
                );
                if field.kind() == "field_identifier" {
                    self.write(field, Use::Value(id));
                }
                id
            }
            "call_expression" => {
                let of = node
                    .child_by_field_name("function")
                    .map_or(NONE, |f| self.value(f, scope));
                let args = self.args(node.child_by_field_name("arguments"), scope);
                self.call(of, args, scope, node)
            }
            "struct_expression" => {
                let path = match node.child_by_field_name("name") {
                    Some(name) => self.path(name, scope, Use::Type),
                    None => return self.rest(node, scope),
                };
                for field in node.child_by_field_name("body").map(parts).unwrap_or_default() {
                    match field.kind() {
                        "field_initializer" => {
                            if let Some(name) = field
                                .child_by_field_name("field")
                                .or_else(|| field.child_by_field_name("name"))
                            {
                                let sym = self.sym(name);
                                self.write(name, Use::Field { path, name: sym });
                            }
                            if let Some(value) = field.child_by_field_name("value") {
                                self.value(value, scope);
                            }
                        }
                        "shorthand_field_initializer" => {
                            for name in parts(field) {
                                self.path(name, scope, Use::Value);
                            }
                        }
                        _ => {
                            self.rest(field, scope);
                        }
                    }
                }
                self.expr(Expr::Make(path), scope, node)
            }
            "closure_expression" => self.closure(node, scope),
            "block" => self.block(node, scope),
            "unsafe_block" | "try_block" | "gen_block" | "async_block" | "const_block" => {
                let mut value = None;
                for part in parts(node) {
                    value = Some(self.value(part, scope));
                }
                value.unwrap_or_else(|| self.expr(Expr::Unknown, scope, node))
            }
            "parenthesized_expression" => match parts(node).first() {
                Some(&inner) => self.value(inner, scope),
                None => self.expr(Expr::Unknown, scope, node),
            },
            "reference_expression" => match node.child_by_field_name("value") {
                Some(value) => self.value(value, scope),
                None => self.rest(node, scope),
            },
            "unary_expression" => match parts(node).first() {
                Some(&inner) => self.value(inner, scope),
                None => self.expr(Expr::Unknown, scope, node),
            },
            "try_expression" => {
                let of = parts(node).first().map_or(NONE, |v| self.value(*v, scope));
                self.expr(Expr::Try(of), scope, node)
            }
            "await_expression" => match parts(node).first() {
                Some(&inner) => self.value(inner, scope),
                None => self.expr(Expr::Unknown, scope, node),
            },
            "tuple_expression" => {
                let parts = parts(node).into_iter().map(|p| self.value(p, scope)).collect();
                self.expr(Expr::Tuple(parts), scope, node)
            }
            "unit_expression" => self.expr(Expr::Lit(Lit::Unit), scope, node),
            "array_expression" => {
                let parts = parts(node).into_iter().map(|p| self.value(p, scope)).collect();
                self.expr(Expr::Array(parts), scope, node)
            }
            "index_expression" => {
                let parts = parts(node);
                let of = parts.first().map_or(NONE, |v| self.value(*v, scope));
                let range = parts.get(1).is_some_and(|i| i.kind() == "range_expression");
                if let Some(at) = parts.get(1) {
                    self.value(*at, scope);
                }
                if range {
                    of
                } else {
                    self.expr(Expr::Index(of), scope, node)
                }
            }
            "type_cast_expression" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.value(value, scope);
                }
                let ty = node.child_by_field_name("type").map_or(NONE, |t| self.ty(t, scope));
                self.expr(Expr::Typed(ty), scope, node)
            }
            "binary_expression" => {
                let left = node.child_by_field_name("left").map(|v| self.value(v, scope));
                if let Some(right) = node.child_by_field_name("right") {
                    self.value(right, scope);
                }
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| self.str(o))
                    .unwrap_or_default();
                match op {
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => self.expr(Expr::Lit(Lit::Bool), scope, node),
                    _ => left.unwrap_or(NONE),
                }
            }
            "if_expression" => {
                // What a condition's `let` binds is seen in the condition and
                // the block after it.
                let inner = self.facts.scope(scope, ScopeKind::Block);
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.condition(condition, inner);
                }
                let mut values = Vec::new();
                if let Some(then) = node.child_by_field_name("consequence") {
                    values.push(self.value(then, inner));
                }
                if let Some(other) = node.child_by_field_name("alternative") {
                    for part in parts(other) {
                        values.push(self.value(part, scope));
                    }
                }
                self.expr(Expr::Any(values), scope, node)
            }
            "while_expression" => {
                let inner = self.facts.scope(scope, ScopeKind::Block);
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.condition(condition, inner);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.value(body, inner);
                }
                self.expr(Expr::Lit(Lit::Unit), scope, node)
            }
            "let_condition" | "let_chain" => {
                self.condition(node, scope);
                self.expr(Expr::Lit(Lit::Bool), scope, node)
            }
            "for_expression" => {
                let over = node.child_by_field_name("value").map_or(NONE, |v| self.value(v, scope));
                let inner = self.facts.scope(scope, ScopeKind::Block);
                let each = self.expr(Expr::Each(over), scope, node);
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    self.pattern(pattern, inner, each, 0, Kind::Variable);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.value(body, inner);
                }
                self.expr(Expr::Lit(Lit::Unit), scope, node)
            }
            "loop_expression" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.value(body, scope);
                }
                self.expr(Expr::Unknown, scope, node)
            }
            "match_expression" => {
                let of = node.child_by_field_name("value").map_or(NONE, |v| self.value(v, scope));
                let mut values = Vec::new();
                for arm in node.child_by_field_name("body").map(parts).unwrap_or_default() {
                    if arm.kind() != "match_arm" {
                        continue;
                    }
                    let inner = self.facts.scope(scope, ScopeKind::Block);
                    if let Some(pattern) = arm.child_by_field_name("pattern") {
                        self.pattern(pattern, inner, of, 0, Kind::Variable);
                    }
                    if let Some(value) = arm.child_by_field_name("value") {
                        values.push(self.value(value, inner));
                    }
                }
                self.expr(Expr::Any(values), scope, node)
            }
            "macro_invocation" => self.macro_call(node, scope),
            "return_expression" => {
                let value = parts(node).first().map(|v| self.value(*v, scope));
                if let (Some(value), Some(all)) = (value, self.returns.last_mut()) {
                    all.push(value);
                }
                self.expr(Expr::Unknown, scope, node)
            }
            "assignment_expression" | "compound_assignment_expr" => {
                self.rest(node, scope);
                self.expr(Expr::Lit(Lit::Unit), scope, node)
            }
            "string_literal" | "raw_string_literal" => self.expr(Expr::Lit(Lit::Str), scope, node),
            "integer_literal" | "float_literal" => self.expr(Expr::Lit(Lit::Number), scope, node),
            "boolean_literal" => self.expr(Expr::Lit(Lit::Bool), scope, node),
            "let_declaration" => {
                self.binding(node, scope);
                self.expr(Expr::Unknown, scope, node)
            }
            "label" | "lifetime" | "char_literal" | "metavariable" | "mutable_specifier" => {
                self.expr(Expr::Unknown, scope, node)
            }
            _ => {
                if self.item(node, scope, None) {
                    return self.expr(Expr::Unknown, scope, node);
                }
                self.rest(node, scope)
            }
        }
    }

    /// Reads an `if`'s or `while`'s condition, and binds what its `let`s do.
    fn condition(&mut self, node: Node, scope: ScopeId) {
        match node.kind() {
            "let_condition" => {
                let of = node.child_by_field_name("value").map_or(NONE, |v| self.value(v, scope));
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    let from = (node.end_byte() as i64 + self.shift).max(0) as u32;
                    self.pattern(pattern, scope, of, from, Kind::Variable);
                }
            }
            "let_chain" => {
                for part in parts(node) {
                    self.condition(part, scope);
                }
            }
            _ => {
                self.value(node, scope);
            }
        }
    }

    fn args(&mut self, node: Option<Node>, scope: ScopeId) -> Vec<ExprId> {
        node.map(parts)
            .unwrap_or_default()
            .into_iter()
            .map(|a| self.value(a, scope))
            .collect()
    }

    fn call(&mut self, of: ExprId, args: Vec<ExprId>, scope: ScopeId, node: Node) -> ExprId {
        let given = args.clone();
        let mut callee = of;
        while let Some(Expr::With { of, .. }) = self.facts.exprs.get(callee as usize) {
            callee = *of;
        }
        if let Some(Expr::Member { called, .. }) = self.facts.exprs.get_mut(callee as usize) {
            *called = true;
        }
        let id = self.expr(Expr::Call { of, args }, scope, node);
        for (i, arg) in given.into_iter().enumerate() {
            if let Some(Expr::Closure { call, at, .. }) = self.facts.exprs.get_mut(arg as usize) {
                *call = id;
                *at = i as u32;
            }
        }
        id
    }

    fn closure(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let inner = self.facts.scope(scope, ScopeKind::Block);
        let closure = self.expr(Expr::Unknown, scope, node);
        let mut params = Vec::new();
        let list = node.child_by_field_name("parameters").map(parts).unwrap_or_default();
        for (at, param) in list.into_iter().enumerate() {
            let given = self.expr(Expr::Given { closure, at: at as u32 }, inner, param);
            let (pattern, ty) = match param.kind() {
                "parameter" => (
                    param.child_by_field_name("pattern"),
                    param.child_by_field_name("type").map_or(NONE, |t| self.ty(t, scope)),
                ),
                _ => (Some(param), NONE),
            };
            params.push(ty);
            let of = if ty == NONE {
                given
            } else {
                let typed = self.expr(Expr::Typed(ty), inner, param);
                self.expr(Expr::Any(vec![typed, given]), inner, param)
            };
            if let Some(pattern) = pattern {
                self.pattern(pattern, inner, of, 0, Kind::Param);
            }
        }
        let ret = node
            .child_by_field_name("return_type")
            .map_or(NONE, |t| self.ty(t, scope));
        self.returns.push(Vec::new());
        let body = node.child_by_field_name("body").map_or(NONE, |b| self.value(b, inner));
        self.returns.pop();
        self.facts.exprs[closure as usize] = Expr::Closure {
            params,
            ret,
            body,
            call: NONE,
            at: 0,
        };
        closure
    }

    /// Reads a macro's arguments as the expressions they look like, which is
    /// what `format!`, `assert!`, `vec!` and most others take.
    fn macro_call(&mut self, node: Node, scope: ScopeId) -> ExprId {
        let mut name = "";
        if let Some(of) = node.child_by_field_name("macro") {
            let last = of.child_by_field_name("name").unwrap_or(of);
            name = self.str(last);
            self.path(of, scope, Use::Macro);
        }
        let tree = parts(node).into_iter().find(|n| n.kind() == "token_tree");
        let Some(tree) = tree.filter(|t| t.byte_range().len() > 2) else {
            return self.expr(Expr::Unknown, scope, node);
        };
        let inside = tree.start_byte() + 1..tree.end_byte() - 1;
        let args = self.arguments(name, inside, scope);
        match name {
            "vec" => self.expr(Expr::Array(args), scope, node),
            "format" | "concat" | "stringify" | "include_str" | "env" => self.expr(Expr::Lit(Lit::Str), scope, node),
            "matches" | "cfg" => self.expr(Expr::Lit(Lit::Bool), scope, node),
            "dbg" => args.first().copied().unwrap_or(NONE),
            _ => self.expr(Expr::Unknown, scope, node),
        }
    }

    fn arguments(&mut self, name: &str, inside: std::ops::Range<usize>, scope: ScopeId) -> Vec<ExprId> {
        let Ok(text) = std::str::from_utf8(&self.text[inside.clone()]) else {
            return Vec::new();
        };
        // Each wrapping reads as Rust with the arguments where they were, but
        // for what comes before them.
        let wraps: &[(&str, &str)] = match name {
            "matches" => &[("fn a(){if let ", "=a{}}")],
            _ if text.trim_start().starts_with('{') || text.contains("=>") => &[("fn a(){m! {", "}}")],
            _ => &[("fn a(){a(", ")}"), ("fn a(){", "}")],
        };
        let mut parser = Parser::new();
        if parser.set_language(&tree_sitter_rust::LANGUAGE.into()).is_err() {
            return Vec::new();
        }
        if name == "matches" {
            return self.matches_macro(text, inside.start, scope);
        }
        for (before, after) in wraps {
            let whole = format!("{before}{text}{after}");
            let Some(tree) = parser.parse(&whole, None) else {
                continue;
            };
            if tree.root_node().has_error() || before.ends_with("m! {") {
                continue;
            }
            let shift = self.shift + inside.start as i64 - before.len() as i64;
            let Some(body) = tree
                .root_node()
                .named_child(0)
                .and_then(|f| f.child_by_field_name("body"))
            else {
                continue;
            };
            let mut inner = Reader {
                text: whole.as_bytes(),
                facts: self.facts,
                shift,
                depth: self.depth,
                modules: Vec::new(),
                returns: vec![Vec::new()],
                owners: self.owners.clone(),
                of: String::new(),
                testing: self.testing,
            };
            if before.ends_with("a(") {
                let call = body.named_child(0).map(|n| {
                    if n.kind() == "expression_statement" {
                        n.named_child(0).unwrap_or(n)
                    } else {
                        n
                    }
                });
                let args = inner.args(call.and_then(|c| c.child_by_field_name("arguments")), scope);
                self.formatted(text, inside.start, scope);
                return args;
            }
            inner.block(body, scope);
            return Vec::new();
        }
        self.pieces(text, inside.start, scope);
        self.formatted(text, inside.start, scope);
        Vec::new()
    }

    /// Reads arguments that aren't Rust as a whole, such as `json!`'s, a value
    /// at a time: what's between commas, colons and arrows, going into braces
    /// where a piece itself isn't Rust.
    fn pieces(&mut self, text: &str, at: usize, scope: ScopeId) {
        if self.depth > DEEPEST {
            return;
        }
        self.depth += 1;
        let bytes = text.as_bytes();
        let (mut start, mut depth, mut i) = (0, 0i32, 0);
        let mut cuts = Vec::new();
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    i += 1;
                    while i < bytes.len() && bytes[i] != b'"' {
                        i += if bytes[i] == b'\\' { 2 } else { 1 };
                    }
                }
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b':' if bytes.get(i + 1) == Some(&b':') => i += 1,
                b',' | b';' | b':' if depth == 0 => {
                    cuts.push(start..i);
                    start = i + 1;
                }
                b'=' if depth == 0 && bytes.get(i + 1) == Some(&b'>') => {
                    cuts.push(start..i);
                    i += 1;
                    start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        cuts.push(start..bytes.len());
        let whole = cuts.len() == 1;
        for cut in cuts {
            let Some(piece) = text.get(cut.clone()) else { continue };
            let trimmed = piece.trim();
            if trimmed.is_empty() || trimmed.starts_with('"') && !trimmed.contains('{') && !trimmed.contains('.') {
                continue;
            }
            let from = at + cut.start;
            if self.piece(piece, from, scope) {
                continue;
            }
            let open = cut.start + piece.len() - piece.trim_start().len();
            let bracketed = matches!(trimmed.as_bytes()[0], b'{' | b'[' | b'(')
                && matches!(trimmed.as_bytes()[trimmed.len() - 1], b'}' | b']' | b')');
            if bracketed && trimmed.len() > 2 {
                self.pieces(&trimmed[1..trimmed.len() - 1], at + open + 1, scope);
            } else if !whole || !bracketed {
                self.tokens(piece, from, scope);
            }
        }
        self.depth -= 1;
    }

    /// Reads one piece as an expression, if it is one.
    fn piece(&mut self, text: &str, at: usize, scope: ScopeId) -> bool {
        let before = "fn a(){a(";
        let whole = format!("{before}{text})}}");
        let mut parser = Parser::new();
        if parser.set_language(&tree_sitter_rust::LANGUAGE.into()).is_err() {
            return false;
        }
        let Some(tree) = parser.parse(&whole, None).filter(|t| !t.root_node().has_error()) else {
            return false;
        };
        let call = tree
            .root_node()
            .named_child(0)
            .and_then(|f| f.child_by_field_name("body"))
            .and_then(|b| b.named_child(0))
            .and_then(|c| c.child_by_field_name("arguments"));
        let mut inner = Reader {
            text: whole.as_bytes(),
            facts: self.facts,
            shift: self.shift + at as i64 - before.len() as i64,
            depth: self.depth,
            modules: Vec::new(),
            returns: vec![Vec::new()],
            owners: self.owners.clone(),
            of: String::new(),
            testing: self.testing,
        };
        inner.args(call, scope);
        true
    }

    /// `matches!(value, pattern if guard)`.
    fn matches_macro(&mut self, text: &str, at: usize, scope: ScopeId) -> Vec<ExprId> {
        let mut depth = 0i32;
        let Some(comma) = text.char_indices().find_map(|(i, c)| {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => return Some(i),
                _ => {}
            }
            None
        }) else {
            return Vec::new();
        };
        let (value, pattern) = (&text[..comma], text[comma + 1..].trim_end().trim_end_matches(','));
        let mut parser = Parser::new();
        if parser.set_language(&tree_sitter_rust::LANGUAGE.into()).is_err() {
            return Vec::new();
        }
        let before = "fn a(){match ";
        let whole = format!("{before}{value}{{{pattern}=>a}}}}");
        let Some(tree) = parser.parse(&whole, None).filter(|t| !t.root_node().has_error()) else {
            self.tokens(text, at, scope);
            return Vec::new();
        };
        // The `{` takes the comma's place.
        let shift = self.shift + at as i64 - before.len() as i64;
        let mut inner = Reader {
            text: whole.as_bytes(),
            facts: self.facts,
            shift,
            depth: self.depth,
            modules: Vec::new(),
            returns: vec![Vec::new()],
            owners: self.owners.clone(),
            of: String::new(),
            testing: self.testing,
        };
        let block = inner.facts.scope(scope, ScopeKind::Block);
        let start = tree.root_node();
        let mut cursor = start.walk();
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            if n.kind() == "match_expression" {
                let of = n.child_by_field_name("value").map_or(NONE, |v| inner.value(v, block));
                let arm = n.child_by_field_name("body").and_then(|b| b.named_child(0));
                if let Some(pattern) = arm.and_then(|a| a.child_by_field_name("pattern")) {
                    inner.pattern(pattern, block, of, 0, Kind::Variable);
                }
                break;
            }
            stack.extend(n.named_children(&mut cursor));
        }
        Vec::new()
    }

    /// The names in a macro's arguments that don't read as Rust: each by
    /// itself, or after what's before its dot.
    fn tokens(&mut self, text: &str, at: usize, scope: ScopeId) {
        let bytes = text.as_bytes();
        let part = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
        let mut i = 0;
        let mut before: Option<(ExprId, usize)> = None;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    i += 1;
                    while i < bytes.len() && bytes[i] != b'"' {
                        i += if bytes[i] == b'\\' { 2 } else { 1 };
                    }
                    i += 1;
                    before = None;
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                }
                b if part(b) && !b.is_ascii_digit() => {
                    let start = i;
                    while i < bytes.len() && part(bytes[i]) {
                        i += 1;
                    }
                    let word = &text[start..i];
                    let prefix = text[..start].trim_end();
                    if prefix.ends_with('\'') || prefix.ends_with('$') {
                        continue;
                    }
                    let byte = (at + start) as i64 + self.shift;
                    let byte = byte.max(0) as u32;
                    let path = prefix.ends_with("::");
                    let joined = path || (prefix.ends_with('.') && !prefix.ends_with(".."));
                    let expr = match word {
                        "self" => Expr::SelfValue,
                        "Self" => Expr::SelfType,
                        "crate" => Expr::Crate,
                        _ => {
                            let name = self.facts.sym(word);
                            match before.filter(|(_, end)| joined && text[*end..start].trim().len() <= 2) {
                                Some((of, _)) => Expr::Member {
                                    of,
                                    name,
                                    path,
                                    called: false,
                                },
                                None if joined => Expr::Unknown,
                                None => Expr::Name(name),
                            }
                        }
                    };
                    let known = matches!(expr, Expr::Name(_) | Expr::Member { .. });
                    let id = self.facts.expr(expr, scope, byte);
                    if known {
                        let call = text[i..].starts_with('!');
                        let what = if call { Use::Macro(id) } else { Use::Value(id) };
                        self.facts.write(byte, word.len() as u32, what);
                    }
                    before = Some((id, i));
                }
                _ => i += 1,
            }
        }
    }

    /// The names a format string takes from around it: `"{path}: {n:>4}"`.
    fn formatted(&mut self, text: &str, at: usize, scope: ScopeId) {
        let bytes = text.as_bytes();
        let mut i = 0;
        while let Some(open) = text[i..].find('"').map(|o| i + o) {
            let mut end = open + 1;
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let mut k = open + 1;
            while k < end.min(bytes.len()) {
                if bytes[k] == b'{' {
                    if bytes.get(k + 1) == Some(&b'{') {
                        k += 2;
                        continue;
                    }
                    let start = k + 1;
                    let mut stop = start;
                    while stop < end && (bytes[stop].is_ascii_alphanumeric() || bytes[stop] == b'_') {
                        stop += 1;
                    }
                    let closes = matches!(bytes.get(stop), Some(b'}' | b':'));
                    if closes && stop > start && !bytes[start].is_ascii_digit() {
                        let name = self.facts.sym(&text[start..stop]);
                        let byte = ((at + start) as i64 + self.shift).max(0) as u32;
                        let id = self.facts.expr(Expr::Name(name), scope, byte);
                        self.facts.write(byte, (stop - start) as u32, Use::Value(id));
                    }
                    k = stop;
                }
                k += 1;
            }
            i = (end + 1).min(text.len());
            if !text.is_char_boundary(i) || i >= text.len() {
                break;
            }
        }
    }
}

/// Whether a name is in one of the choices of an `a | b` pattern.
fn node_in_or(node: Node) -> bool {
    let mut at = node.parent();
    while let Some(n) = at {
        match n.kind() {
            "or_pattern" => return true,
            "match_arm" | "let_condition" | "let_declaration" | "block" => return false,
            _ => at = n.parent(),
        }
    }
    false
}
