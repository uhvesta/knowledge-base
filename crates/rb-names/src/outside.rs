//! What Rust's own library gives, as far as following a chain through it
//! takes: `rows.iter().filter(|r| r.kept).next()?.name`.

use crate::model::ExprId;
use crate::resolve::{Resolver, Ty};

pub fn is_pointer(name: &str) -> bool {
    matches!(
        name,
        "Arc"
            | "Rc"
            | "Box"
            | "Cow"
            | "Pin"
            | "Ref"
            | "RefMut"
            | "MutexGuard"
            | "RwLockReadGuard"
            | "RwLockWriteGuard"
            | "LazyLock"
            | "OnceLock"
            | "ManuallyDrop"
            | "AssertUnwindSafe"
            | "Reverse"
            | "Wrapping"
            | "Future"
            | "BoxFuture"
            | "LocalBoxFuture"
    )
}

/// Whether a type is a list, a set or a map, which code can start empty and
/// fill later.
pub fn is_filled(name: &str) -> bool {
    is_map(name)
        || matches!(
            name,
            "Vec"
                | "VecDeque"
                | "HashSet"
                | "BTreeSet"
                | "BinaryHeap"
                | "LinkedList"
                | "Array"
                | "Set"
                | "list"
                | "set"
        )
}

pub fn is_map(name: &str) -> bool {
    matches!(
        name,
        "HashMap" | "BTreeMap" | "IndexMap" | "FxHashMap" | "Map" | "Record"
    )
}

/// A type's name, which starts with a capital, or a built-in one.
pub fn is_type(name: &str) -> bool {
    name.starts_with(|c: char| c.is_uppercase())
        || matches!(
            name,
            "str" | "bool" | "char" | "usize" | "u8" | "u32" | "u64" | "i32" | "i64" | "f32" | "f64"
        )
}

/// What a type has from outside without a line of its own, by a `derive` or
/// by the traits everything has.
pub fn is_derived(name: &str) -> bool {
    matches!(
        name,
        "clone"
            | "clone_from"
            | "to_owned"
            | "to_string"
            | "default"
            | "eq"
            | "ne"
            | "cmp"
            | "partial_cmp"
            | "hash"
            | "fmt"
            | "into"
            | "try_into"
            | "from"
            | "try_from"
            | "borrow"
            | "borrow_mut"
            | "type_id"
            | "serialize"
            | "deserialize"
    )
}

/// A method most types from outside have: with nothing known of what it's
/// called on, it's far more likely theirs than one of the checkout's.
pub fn is_common(name: &str) -> bool {
    matches!(
        name,
        "new"
            | "map"
            | "get"
            | "len"
            | "iter"
            | "push"
            | "insert"
            | "remove"
            | "contains"
            | "clone"
            | "into"
            | "from"
            | "next"
            | "find"
            | "filter"
            | "collect"
            | "unwrap"
            | "is_empty"
            | "extend"
            | "clear"
            | "take"
            | "join"
            | "split"
            | "trim"
            | "parse"
            | "write"
            | "read"
            | "lock"
            | "send"
            | "recv"
            | "borrow"
            | "as_str"
            | "as_ref"
            | "to_string"
            | "min"
            | "max"
            | "any"
            | "all"
            | "and"
            | "or"
            | "ok"
            | "err"
            | "last"
            | "first"
            | "sort"
            | "pop"
            | "position"
            | "start"
            | "end"
            | "flush"
            | "wait"
            | "spawn"
            | "exists"
            | "display"
            | "path"
            | "arg"
            | "args"
            | "status"
            | "output"
            | "replace"
            | "update"
            | "then"
            | "count"
            | "sum"
            | "rev"
            | "zip"
            | "chain"
            | "skip"
            | "get_mut"
            | "keys"
            | "values"
            | "entry"
            | "drain"
            | "retain"
            | "set"
            | "id"
    )
}

/// The kinds of type the methods below tell apart.
#[derive(PartialEq)]
enum Of {
    Option,
    Result,
    Map,
    List,
    Iter,
    Other,
}

fn kind(name: &str) -> Of {
    match name {
        "Option" => Of::Option,
        "Result" => Of::Result,
        _ if is_map(name) => Of::Map,
        "Vec" | "VecDeque" | "HashSet" | "BTreeSet" | "BinaryHeap" | "SmallVec" | "ArrayVec" | "IndexSet" => Of::List,
        "Iter"
        | "Iterator"
        | "IntoIterator"
        | "DoubleEndedIterator"
        | "ExactSizeIterator"
        | "Peekable"
        | "Rev"
        | "IntoIter" => Of::Iter,
        _ => Of::Other,
    }
}

/// What a call of something outside the checkout gives: `name`, on `of`.
pub fn call(at: &Resolver, file: u32, name: &str, of: Option<&Ty>, turbofish: Option<Ty>, args: &[ExprId]) -> Ty {
    let arg = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.type_of(file, a));
    let gives = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.result_of(file, a));
    let Some(of) = of else {
        return match name {
            "Some" => Ty::out("Option", vec![arg(0)]),
            "Ok" => Ty::out("Result", vec![arg(0)]),
            "Err" => Ty::out("Result", vec![Ty::Unknown, arg(0)]),
            _ => Ty::Unknown,
        };
    };
    match name {
        // A `derive`'s.
        "default" | "from" if matches!(of, Ty::Def { .. }) => return of.clone(),
        // `std::mem::take(&mut self.rows)`.
        "take" | "replace" if matches!(of, Ty::Out { name, .. } if &**name == "mem") => return arg(0),
        "clone" | "to_owned" | "as_ref" | "as_mut" | "borrow" | "borrow_mut" | "by_ref" | "cloned" | "copied"
        | "as_deref" | "as_deref_mut" | "deref" | "deref_mut" | "as_slice" | "as_mut_slice" | "to_vec" | "await" => {
            return match of {
                Ty::Out { name, args } if matches!(&**name, "RefCell" | "Cell") => {
                    args.first().cloned().unwrap_or(Ty::Unknown)
                }
                _ => of.clone(),
            };
        }
        _ => {}
    }
    if let Some(ty) = shared(at, file, name, of, args) {
        return ty;
    }
    let through = at.through(of);
    let Ty::Out { name: ty, args: inner } = &through else {
        return match &through {
            Ty::Bounds(all) => all
                .iter()
                .filter(|t| matches!(t, Ty::Out { .. }))
                .map(|t| call(at, file, name, Some(t), turbofish.clone(), args))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
            Ty::Def { .. } if is_iterating(name) => {
                // A type of the checkout's own that is an iterator.
                let item = at.element(&through, false);
                call(at, file, name, Some(&Ty::out("Iter", vec![item])), turbofish, args)
            }
            _ => Ty::Unknown,
        };
    };
    let first = || inner.first().cloned().unwrap_or(Ty::Unknown);
    let second = || inner.get(1).cloned().unwrap_or(Ty::Unknown);
    let option = |t: Ty| Ty::out("Option", vec![t]);
    let iter = |t: Ty| Ty::out("Iter", vec![t]);
    match name {
        // `Arc::new(x)`, `Mutex::new(x)`, `Vec::new()`.
        "new" | "from" | "pin" | "with_capacity" | "default" | "from_iter" => {
            return match arg(0) {
                _ if !inner.is_empty() => through.clone(),
                Ty::Unknown => Ty::out(ty, Vec::new()),
                given if name == "new" || name == "pin" => {
                    if is_pointer(ty) || matches!(&**ty, "Mutex" | "RwLock" | "RefCell" | "Cell") {
                        Ty::out(ty, vec![given])
                    } else {
                        Ty::out(ty, Vec::new())
                    }
                }
                _ => Ty::out(ty, Vec::new()),
            };
        }
        "lock" | "read" | "write" | "try_lock" if matches!(&**ty, "Mutex" | "RwLock") => {
            return Ty::out("Result", vec![first()]);
        }
        "get" | "take" | "replace" | "into_inner" if matches!(&**ty, "Cell" | "RefCell") => return first(),
        "get_mut" | "into_inner" if matches!(&**ty, "Mutex" | "RwLock") => return Ty::out("Result", vec![first()]),
        "get_or_init" => return first(),
        _ => {}
    }
    match kind(ty) {
        Of::Option | Of::Result => match name {
            "unwrap" | "expect" | "unwrap_or" | "unwrap_or_default" | "unwrap_or_else" | "insert" | "get_or_insert"
            | "get_or_insert_with" | "unwrap_unchecked" => match first() {
                Ty::Unknown => arg(0),
                known => known,
            },
            "map" => Ty::out(ty, vec![gives(0), second()]),
            "and_then" => gives(0),
            "ok" => option(first()),
            "err" | "unwrap_err" => second(),
            "map_or" | "map_or_else" => match arg(0) {
                Ty::Unknown | Ty::Closure { .. } => gives(1),
                known => known,
            },
            "ok_or" | "ok_or_else" => Ty::out("Result", vec![first(), arg(0)]),
            "map_err" => Ty::out(ty, vec![first(), gives(0)]),
            "iter" | "iter_mut" | "into_iter" => iter(first()),
            "zip" => option(Ty::Tuple(vec![first(), at.element(&arg(0), false)].into())),
            "transpose" => match first() {
                Ty::Out { name: of, args } => Ty::Out {
                    name: of,
                    args: vec![Ty::out(ty, args.to_vec())].into(),
                },
                _ => Ty::Unknown,
            },
            "flatten" => first(),
            "filter" | "or" | "or_else" | "xor" | "take" | "replace" | "take_if" | "inspect" | "inspect_err" => {
                through.clone()
            }
            _ => Ty::Unknown,
        },
        Of::Map => match name {
            "get" | "get_mut" | "remove" | "insert" => option(second()),
            "entry" => Ty::out("Entry", vec![second()]),
            "values" | "values_mut" | "into_values" => iter(second()),
            "keys" | "into_keys" => iter(first()),
            "iter" | "iter_mut" | "into_iter" | "drain" => iter(Ty::Tuple(inner.clone())),
            "first_key_value" | "last_key_value" | "pop_first" | "pop_last" | "get_key_value" | "remove_entry" => {
                option(Ty::Tuple(inner.clone()))
            }
            _ => iterated(at, file, name, &Ty::Tuple(inner.clone()), turbofish, args),
        },
        Of::List => match name {
            "iter" | "iter_mut" | "into_iter" | "drain" => iter(first()),
            "first" | "last" | "get" | "get_mut" | "pop" | "pop_front" | "pop_back" | "front" | "back"
            | "first_mut" | "last_mut" | "back_mut" | "front_mut" | "take" | "pop_first" | "pop_last" | "peek" => {
                option(first())
            }
            "remove" | "swap_remove" => first(),
            "split_off" | "chunks_by" => through.clone(),
            "windows" | "chunks" | "split" | "chunk_by" | "chunks_exact" => iter(through.clone()),
            "split_first" | "split_last" => option(Ty::Tuple(vec![first(), through.clone()].into())),
            "split_at" => Ty::Tuple(vec![through.clone(), through.clone()].into()),
            "union" | "intersection" | "difference" => iter(first()),
            "concat" => first(),
            _ => iterated(at, file, name, &first(), turbofish, args),
        },
        Of::Iter => iterated(at, file, name, &first(), turbofish, args),
        Of::Other => match (&**ty, name) {
            ("Entry", "or_default" | "or_insert" | "or_insert_with") => first(),
            ("Entry", "and_modify") => through.clone(),
            (
                "str" | "String",
                "lines" | "split" | "split_whitespace" | "splitn" | "rsplit" | "matches" | "rsplitn"
                | "split_terminator",
            ) => iter(Ty::out("str", Vec::new())),
            ("str" | "String", "chars") => iter(Ty::out("char", Vec::new())),
            ("str" | "String", "char_indices") => iter(Ty::Tuple(
                vec![Ty::out("usize", Vec::new()), Ty::out("char", Vec::new())].into(),
            )),
            ("str" | "String", "split_once" | "rsplit_once") => {
                let text = Ty::out("str", Vec::new());
                option(Ty::Tuple(vec![text.clone(), text].into()))
            }
            ("str" | "String", "strip_prefix" | "strip_suffix" | "get") => option(Ty::out("str", Vec::new())),
            ("str" | "String", "trim" | "trim_start" | "trim_end" | "as_str" | "trim_matches") => {
                Ty::out("str", Vec::new())
            }
            _ if name == "iter" => iter(Ty::Unknown),
            _ => Ty::Unknown,
        },
    }
}

/// What GPUI's handles give, which its apps go through for everything: an
/// `Entity<T>` read or updated, and a `Context<T>`.
fn shared(at: &Resolver, file: u32, name: &str, of: &Ty, args: &[ExprId]) -> Option<Ty> {
    let Ty::Out { name: ty, args: inner } = of else {
        return None;
    };
    let closure = || {
        args.iter()
            .rev()
            .map(|&a| at.result_of(file, a))
            .find(|t| *t != Ty::Unknown)
    };
    let same = || inner.first().cloned();
    match (&**ty, name) {
        ("Entity" | "WeakEntity", "read") => same(),
        ("Entity", "update" | "read_with" | "update_in") => closure(),
        ("WeakEntity", "update" | "read_with" | "update_in") => Some(Ty::out("Result", vec![closure()?])),
        ("Entity", "downgrade") | ("Context", "weak_entity") => Some(Ty::out("WeakEntity", inner.to_vec())),
        ("WeakEntity", "upgrade") => Some(Ty::out("Option", vec![Ty::out("Entity", inner.to_vec())])),
        ("Context", "entity") => Some(Ty::out("Entity", inner.to_vec())),
        ("Context" | "App" | "TestAppContext" | "HeadlessAppContext" | "VisualTestContext", "new")
            if !args.is_empty() =>
        {
            Some(Ty::out("Entity", vec![closure()?]))
        }
        ("LocalKey", "with" | "with_borrow" | "with_borrow_mut") => closure(),
        _ => None,
    }
}

fn is_iterating(name: &str) -> bool {
    matches!(
        name,
        "map"
            | "filter"
            | "filter_map"
            | "flat_map"
            | "enumerate"
            | "zip"
            | "take"
            | "skip"
            | "chain"
            | "collect"
            | "find"
            | "any"
            | "all"
            | "for_each"
            | "fold"
            | "rev"
            | "peekable"
            | "into_iter"
    )
}

/// An iterator's own methods.
fn iterated(at: &Resolver, file: u32, name: &str, item: &Ty, turbofish: Option<Ty>, args: &[ExprId]) -> Ty {
    let gives = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.result_of(file, a));
    let arg = |i: usize| args.get(i).map_or(Ty::Unknown, |&a| at.type_of(file, a));
    let iter = |t: Ty| Ty::out("Iter", vec![t]);
    let option = |t: Ty| Ty::out("Option", vec![t]);
    match name {
        "filter" | "skip" | "take" | "rev" | "peekable" | "inspect" | "take_while" | "skip_while" | "step_by"
        | "fuse" | "chain" | "into_iter" | "iter" | "cycle" | "by_ref" => iter(item.clone()),
        "map" | "map_while" if name == "map" => iter(gives(0)),
        "filter_map" | "flat_map" | "map_while" => iter(at.element(&gives(0), false)),
        "flatten" => iter(at.element(item, false)),
        "enumerate" => iter(Ty::Tuple(vec![Ty::out("usize", Vec::new()), item.clone()].into())),
        "zip" => iter(Ty::Tuple(vec![item.clone(), at.element(&arg(0), false)].into())),
        "scan" => iter(at.element(&gives(1), false)),
        "next" | "last" | "find" | "nth" | "max" | "min" | "max_by_key" | "min_by_key" | "max_by" | "min_by"
        | "reduce" | "peek" | "next_back" | "rfind" | "next_if" => option(item.clone()),
        "find_map" => gives(0),
        "fold" => arg(0),
        "partition" => {
            let list = Ty::out("Vec", vec![item.clone()]);
            Ty::Tuple(vec![list.clone(), list].into())
        }
        "collect" | "sum" | "product" | "try_collect" => match turbofish {
            Some(Ty::Out { name, args }) if args.iter().all(|a| *a == Ty::Unknown) => Ty::Out {
                name: name.clone(),
                args: collected(&name, item).into(),
            },
            Some(ty) => ty,
            // What it's collected into isn't written: a list is likeliest,
            // and only what's in it is used.
            None => Ty::out(
                if matches!(item, Ty::Tuple(p) if p.len() == 2) {
                    "Collected"
                } else {
                    "Vec"
                },
                collected("Vec", item),
            ),
        },
        _ => Ty::Unknown,
    }
}

fn collected(into: &str, item: &Ty) -> Vec<Ty> {
    match item {
        Ty::Tuple(parts) if is_map(into) => parts.to_vec(),
        // `collect::<Result<Vec<_>, _>>()`.
        Ty::Out { args, .. } if matches!(into, "Result" | "Option") => {
            vec![Ty::out("Vec", args.first().cloned().into_iter().collect())]
        }
        _ => vec![item.clone()],
    }
}

/// What a method from outside gives a closure's parameter `at`, the closure
/// being the call's argument `arg`.
pub fn given(res: &Resolver, file: u32, name: &str, of: &Ty, args: &[ExprId], arg: u32, at: u32) -> Ty {
    if let Ty::Out { name: ty, args: inner } = of {
        match (&**ty, name, at) {
            ("Entity" | "WeakEntity", "update" | "update_in" | "read_with", 0)
            | ("Context", "listener" | "processor", 0)
            | ("LocalKey", "with" | "with_borrow" | "with_borrow_mut", 0) => {
                return inner.first().cloned().unwrap_or(Ty::Unknown);
            }
            ("Entity" | "WeakEntity", "update", 1) => return Ty::out("Context", inner.to_vec()),
            ("Entity" | "WeakEntity", "update_in", 2) | ("Context", "listener", 3) => {
                return Ty::out("Context", inner.to_vec());
            }
            ("Context", "spawn" | "spawn_in", 0) => return Ty::out("WeakEntity", inner.to_vec()),
            ("Context" | "App" | "TestAppContext" | "HeadlessAppContext", "new", 0) => {
                // `cx.new(|cx| Page::new(cx))`: a context of what it makes.
                let made = args.first().map_or(Ty::Unknown, |&a| res.result_of(file, a));
                return Ty::out("Context", vec![made]);
            }
            ("Context", _, 0) => return inner.first().cloned().unwrap_or(Ty::Unknown),
            _ => {}
        }
    }
    let through = res.through(of);
    let Ty::Out { name: ty, args: inner } = &through else {
        return match &through {
            Ty::Bounds(all) => all
                .iter()
                .filter(|t| matches!(t, Ty::Out { .. }))
                .map(|t| given(res, file, name, t, args, arg, at))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
            Ty::Def { .. } if is_iterating(name) => {
                let item = res.element(&through, false);
                given(res, file, name, &Ty::out("Iter", vec![item]), args, arg, at)
            }
            _ => Ty::Unknown,
        };
    };
    let first = || inner.first().cloned().unwrap_or(Ty::Unknown);
    let second = || inner.get(1).cloned().unwrap_or(Ty::Unknown);
    match kind(ty) {
        Of::Option | Of::Result => match name {
            "map_err" | "unwrap_or_else" | "or_else" | "inspect_err" => second(),
            "map_or_else" if arg == 0 => second(),
            _ => first(),
        },
        Of::Map if name == "retain" => inner.get(at as usize).cloned().unwrap_or(Ty::Unknown),
        Of::Other if &**ty == "Entry" => first(),
        Of::Other if matches!(&**ty, "str" | "String") => Ty::out("char", Vec::new()),
        Of::Other => Ty::Unknown,
        _ => match name {
            "fold" | "try_fold" | "scan" if at == 0 => args.first().map_or(Ty::Unknown, |&a| res.type_of(file, a)),
            _ if is_map(ty) => Ty::Tuple(inner.clone()),
            _ => first(),
        },
    }
}
