//! What the readers of TypeScript, Python and Go share.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::model::*;

/// How deep into nested code to read. The rest of a deeper nest, which only
/// generated code has, is left unread.
const DEEPEST: u32 = 1_500;

/// Where a type's members go.
pub type Members = HashMap<Sym, Vec<DefId>>;

pub struct Reader<'a> {
    pub text: &'a [u8],
    pub facts: &'a mut Facts,
    depth: u32,
    /// What each function around this returns, and what's wanted of it.
    pub returns: Vec<(Vec<ExprId>, Option<ExprId>)>,
    /// The functions and types this is in.
    pub owners: Vec<String>,
    /// Whether the whole file is tests.
    pub testing: bool,
}

pub fn named(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect()
}

/// The first child that isn't a comment.
pub fn first(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find(|n| n.kind() != "comment")
}

pub fn field<'t>(node: Node<'t>, name: &str) -> Option<Node<'t>> {
    node.child_by_field_name(name)
}

/// Every child a field has.
pub fn fields<'t>(node: Node<'t>, name: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(name, &mut cursor)
        .filter(|n| n.is_named())
        .collect()
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str, facts: &'a mut Facts) -> Reader<'a> {
        Reader {
            text: text.as_bytes(),
            facts,
            depth: 0,
            returns: Vec::new(),
            owners: Vec::new(),
            testing: false,
        }
    }

    /// Goes a level deeper, unless it's too deep already.
    pub fn enter(&mut self) -> bool {
        if self.depth >= DEEPEST {
            return false;
        }
        self.depth += 1;
        true
    }

    pub fn leave(&mut self) {
        self.depth -= 1;
    }

    pub fn str(&self, node: Node) -> &'a str {
        let text = self.text;
        std::str::from_utf8(&text[node.byte_range()]).unwrap_or_default()
    }

    pub fn sym(&mut self, node: Node) -> Sym {
        let text = self.str(node);
        self.facts.sym(text)
    }

    pub fn write(&mut self, node: Node, what: Use) {
        self.facts
            .write(node.start_byte() as u32, node.byte_range().len() as u32, what);
    }

    pub fn def(&mut self, node: Node, kind: Kind, scope: ScopeId, from: u32, bind: Bind) -> Def {
        let (line, col) = self.facts.place(node.start_byte() as u32);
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

    pub fn define(&mut self, node: Node, kind: Kind, scope: ScopeId, from: u32, bind: Bind) -> DefId {
        let def = self.def(node, kind, scope, from, bind);
        let id = self.facts.define(def);
        self.write(node, Use::Def(id));
        id
    }

    pub fn member(&mut self, node: Node, kind: Kind, scope: ScopeId, bind: Bind, members: &mut Members) -> DefId {
        let def = self.def(node, kind, scope, 0, bind);
        let name = def.name;
        let id = self.facts.hold(def);
        members.entry(name).or_default().push(id);
        self.write(node, Use::Def(id));
        id
    }

    pub fn at(&mut self, expr: Expr, scope: ScopeId, node: Node) -> ExprId {
        self.facts.expr(expr, scope, node.start_byte() as u32)
    }

    pub fn unknown(&mut self, scope: ScopeId, node: Node) -> ExprId {
        self.at(Expr::Unknown, scope, node)
    }

    pub fn untyped(&mut self) -> TyId {
        self.facts.ty(TyExpr::Unknown)
    }

    /// Lists a definition in the file's outline. `node` is all of it.
    pub fn list(&mut self, def: DefId, node: Node) {
        let word = match node.kind() {
            "method_signature" | "abstract_method_signature" | "method_elem" => "declaration",
            _ => "",
        };
        self.list_as(def, node, word);
    }

    /// The same, for what's declared as something its kind doesn't say.
    pub fn list_as(&mut self, def: DefId, node: Node, word: &'static str) {
        let end = self.facts.place((node.end_byte() as u32).saturating_sub(1)).0;
        self.facts.items.push(Item {
            def,
            end,
            owners: self.owners.clone(),
            of: String::new(),
            word,
            test: self.testing,
        });
    }

    /// A type's place among the file's, for the definition `def`.
    pub fn declare(
        &mut self,
        def: DefId,
        generics: Vec<Sym>,
        members: Members,
        bases: Vec<TyId>,
        alias: TyId,
    ) -> TypeId {
        self.facts.types.push(TypeDecl {
            def,
            generics,
            members,
            given: Members::new(),
            bases,
            alias,
            of: NONE,
        });
        self.facts.types.len() as TypeId - 1
    }

    /// A type with no name of its own, written at `node`.
    pub fn own_type(&mut self, node: Node, scope: ScopeId, members: Members, bases: Vec<TyId>) -> TyId {
        let (line, col) = self.facts.place(node.start_byte() as u32);
        let id = self.facts.types.len() as TypeId;
        let name = self.facts.sym("");
        let def = self.facts.hold(Def {
            name,
            kind: Kind::Struct,
            line,
            col,
            scope,
            from: 0,
            bind: Bind::Type(id),
        });
        self.declare(def, Vec::new(), members, bases, NONE);
        self.facts.ty(TyExpr::Own(def))
    }

    /// A function's place among the file's.
    pub fn func(&mut self, func: Func) -> Bind {
        self.facts.fns.push(func);
        Bind::Func(self.facts.fns.len() as u32 - 1)
    }
}

/// Those in brackets, each with how many commas are before it: Rust's `_` isn't
/// a node of its own, and `(_, row)` has `row` second, as `[, setRow]` does in
/// JavaScript.
pub fn slots(node: Node) -> Vec<(u32, Node)> {
    let mut cursor = node.walk();
    let (mut at, mut inside) = (0, false);
    let mut all = Vec::new();
    for part in node.children(&mut cursor) {
        match part.kind() {
            "(" | "[" => inside = true,
            "," => at += 1,
            "attribute_item" | "comment" | "line_comment" | "block_comment" => {}
            _ if inside && part.is_named() => all.push((at, part)),
            _ => {}
        }
    }
    all
}
