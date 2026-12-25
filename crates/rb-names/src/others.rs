//! What JavaScript's, Python's and Go's own libraries give, as far as
//! following a chain through them takes: `rows.filter(r => r.kept)[0].name`.
//! Their readers write a list as `Vec`, a map as `Map` and text as `str`.

use crate::model::{ExprId, Lang};
use crate::resolve::{Resolver, Ty};

pub fn is_promise(name: &str) -> bool {
    matches!(
        name,
        "Promise" | "PromiseLike" | "Awaitable" | "Coroutine" | "Task" | "Future"
    )
}

/// Methods many types from outside have, besides Rust's.
pub fn is_common(name: &str) -> bool {
    matches!(
        name,
        "forEach"
            | "length"
            | "size"
            | "name"
            | "type"
            | "value"
            | "message"
            | "then"
            | "catch"
            | "finally"
            | "slice"
            | "splice"
            | "concat"
            | "includes"
            | "indexOf"
            | "startsWith"
            | "endsWith"
            | "has"
            | "add"
            | "delete"
            | "on"
            | "emit"
            | "once"
            | "off"
            | "call"
            | "apply"
            | "bind"
            | "toString"
            | "test"
            | "exec"
            | "match"
            | "reduce"
            | "some"
            | "every"
            | "entries"
            | "items"
            | "append"
            | "index"
            | "format"
            | "strip"
            | "encode"
            | "decode"
            | "lower"
            | "upper"
            | "copy"
            | "close"
            | "open"
            | "group"
            | "sub"
            | "search"
            | "Error"
            | "String"
            | "Close"
            | "Read"
            | "Write"
            | "Lock"
            | "Unlock"
            | "Done"
            | "Add"
            | "Wait"
            | "Len"
    )
}

fn list(of: Ty) -> Ty {
    Ty::out("Vec", vec![of])
}

fn text() -> Ty {
    Ty::out("str", Vec::new())
}

fn number() -> Ty {
    Ty::out("number", Vec::new())
}

fn is_list(name: &str) -> bool {
    matches!(name, "Vec" | "Iter")
}

fn is_map(name: &str) -> bool {
    name == "Map"
}

/// What a call of `name` gives: on `of`, or by itself.
pub fn call(at: &Resolver, lang: Lang, file: u32, name: &str, of: Option<&Ty>, args: &[ExprId]) -> Ty {
    if let Some(Ty::Bounds(all)) = of {
        return all
            .iter()
            .map(|t| call(at, lang, file, name, Some(t), args))
            .find(|t| *t != Ty::Unknown)
            .unwrap_or(Ty::Unknown);
    }
    match lang {
        Lang::Web => web(at, file, name, of, args),
        Lang::Python => python(at, file, name, of, args),
        _ => Ty::Unknown,
    }
}

fn web(at: &Resolver, file: u32, name: &str, of: Option<&Ty>, args: &[ExprId]) -> Ty {
    let arg = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.type_of(file, a));
    let gives = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.result_of(file, a));
    let promise = |t: Ty| Ty::out("Promise", vec![t]);
    let awaited = |t: Ty| match t {
        Ty::Out { name, args } if is_promise(&name) => args.first().cloned().unwrap_or(Ty::Unknown),
        t => t,
    };
    let Some(of) = of else {
        return match name {
            "useState" => match arg(0) {
                closure @ Ty::Closure { .. } => Ty::Tuple(vec![at.returned(&closure), Ty::Unknown].into()),
                ty => Ty::Tuple(vec![ty, Ty::Unknown].into()),
            },
            "useMemo" => gives(0),
            "useCallback" | "structuredClone" => arg(0),
            "String" => text(),
            "Number" => number(),
            _ => Ty::Unknown,
        };
    };
    let Ty::Out { name: ty, args: inner } = at.through(of) else {
        return Ty::Unknown;
    };
    let first = || inner.first().cloned().unwrap_or(Ty::Unknown);
    let second = || inner.get(1).cloned().unwrap_or(Ty::Unknown);
    match (&*ty, name) {
        ("Object", "values") => list(match arg(0) {
            Ty::Out { args, .. } => args.last().cloned().unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }),
        ("Object", "keys") => list(text()),
        ("Object", "entries") => list(Ty::Tuple(
            vec![
                text(),
                match arg(0) {
                    Ty::Out { args, .. } => args.last().cloned().unwrap_or(Ty::Unknown),
                    _ => Ty::Unknown,
                },
            ]
            .into(),
        )),
        ("Object", "freeze" | "assign" | "seal") => arg(0),
        ("Array", "from") => match gives(1) {
            Ty::Unknown => list(at.element(&arg(0), false)),
            made => list(made),
        },
        ("Array", "of") => list(arg(0)),
        ("Promise", "all" | "allSettled") if inner.is_empty() => promise(match arg(0) {
            Ty::Tuple(parts) => Ty::Tuple(parts.iter().map(|t| awaited(t.clone())).collect()),
            Ty::Out { args, .. } => list(awaited(args.first().cloned().unwrap_or(Ty::Unknown))),
            _ => Ty::Unknown,
        }),
        ("Promise", "resolve") => promise(awaited(arg(0))),
        ("Promise", "then") => promise(awaited(gives(0))),
        ("Promise", "catch" | "finally") => promise(first()),
        ("Map", "get") => second(),
        ("Map", "values") => list(second()),
        ("Map", "keys") => list(first()),
        ("Map", "entries") => list(Ty::Tuple(inner.clone())),
        ("str", "split" | "match" | "matchAll") => list(text()),
        ("str", _) => text(),
        (ty, _) if is_list(ty) => match name {
            "map" => list(gives(0)),
            "flatMap" => list(match gives(0) {
                Ty::Out { args, .. } => args.first().cloned().unwrap_or(Ty::Unknown),
                ty => ty,
            }),
            "find" | "at" | "pop" | "shift" | "findLast" => first(),
            "reduce" | "reduceRight" => arg(1),
            "flat" => list(at.element(&first(), false)),
            "entries" => list(Ty::Tuple(vec![number(), first()].into())),
            "join" => text(),
            "filter" | "slice" | "concat" | "sort" | "reverse" | "toSorted" | "toReversed" | "splice" | "values"
            | "fill" | "with" | "toSpliced" => list(first()),
            _ => Ty::Unknown,
        },
        _ => Ty::Unknown,
    }
}

fn python(at: &Resolver, file: u32, name: &str, of: Option<&Ty>, args: &[ExprId]) -> Ty {
    let arg = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.type_of(file, a));
    let gives = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.result_of(file, a));
    let item = |i: usize| at.element(&arg(i), false);
    let Some(of) = of else {
        return match name {
            "list" | "sorted" | "set" | "tuple" | "reversed" | "iter" | "frozenset" | "deque" => list(item(0)),
            "filter" => list(item(1)),
            "map" => list(gives(0)),
            "next" | "max" | "min" => item(0),
            "enumerate" => list(Ty::Tuple(vec![number(), item(0)].into())),
            "zip" => list(Ty::Tuple((0..args.len()).map(item).collect())),
            "dict" | "copy" | "deepcopy" | "replace" => arg(0),
            "str" | "repr" => text(),
            "int" | "len" | "float" | "sum" => number(),
            _ => Ty::Unknown,
        };
    };
    let through = at.through(of);
    let Ty::Out { name: ty, args: inner } = &through else {
        return Ty::Unknown;
    };
    let first = || inner.first().cloned().unwrap_or(Ty::Unknown);
    let second = || inner.get(1).cloned().unwrap_or(Ty::Unknown);
    match (&**ty, name) {
        ("Map", "get" | "pop" | "setdefault") => second(),
        ("Map", "items") => list(Ty::Tuple(inner.clone())),
        ("Map", "values") => list(second()),
        ("Map", "keys") => list(first()),
        ("Map", "copy") => through.clone(),
        ("copy", "copy" | "deepcopy") | ("dataclasses", "replace") => arg(0),
        ("str", "split" | "splitlines" | "rsplit") => list(text()),
        ("str", _) => text(),
        (ty, "pop") if is_list(ty) => first(),
        (ty, "copy" | "union" | "intersection" | "difference") if is_list(ty) => list(first()),
        _ => Ty::Unknown,
    }
}

/// What a method from outside gives the parameter `param` of the function it's
/// given.
pub fn given(at: &Resolver, file: u32, name: &str, of: &Ty, args: &[ExprId], param: u32) -> Ty {
    if let Ty::Bounds(all) = of {
        return all
            .iter()
            .map(|t| given(at, file, name, t, args, param))
            .find(|t| *t != Ty::Unknown)
            .unwrap_or(Ty::Unknown);
    }
    let Ty::Out { name: ty, args: inner } = at.through(of) else {
        return Ty::Unknown;
    };
    let first = || inner.first().cloned().unwrap_or(Ty::Unknown);
    match (&*ty, name, param) {
        ("Array", "from", 0) => args
            .first()
            .map_or(Ty::Unknown, |&a| at.element(&at.type_of(file, a), false)),
        ("Promise", "then", 0) => first(),
        (ty, "forEach", 0) if is_map(ty) => inner.get(1).cloned().unwrap_or(Ty::Unknown),
        (ty, "forEach", 1) if is_map(ty) => first(),
        (ty, "reduce" | "reduceRight", 0) if is_list(ty) => match args.get(1) {
            Some(&start) => at.type_of(file, start),
            None => first(),
        },
        (ty, "reduce" | "reduceRight" | "sort" | "toSorted", 1) if is_list(ty) => first(),
        (ty, _, 0) if is_list(ty) => first(),
        (ty, _, 1) if is_list(ty) => number(),
        _ => Ty::Unknown,
    }
}
