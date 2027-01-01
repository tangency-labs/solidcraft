//! Which names in iterator closures and loops stand for elements of a collection.

use syn::visit::{self, Visit};
use syn::{Expr, ExprClosure, ExprMethodCall, Ident, Pat};

/// All names a pattern introduces, including ones that hide outer element bindings.
pub(super) fn bindings(pat: &Pat) -> Vec<Ident> {
    #[derive(Default)]
    struct Names(Vec<Ident>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0.push(p.ident.clone());
            visit::visit_pat_ident(self, p);
        }
    }
    let mut names = Names::default();
    names.visit_pat(pat);
    names.0
}

/// Keep the shape of nested zips so `((i, x), y)` does not turn an index into array data.
enum Item {
    Element,
    Index,
    Pair(Box<(Item, Item)>),
}

impl Item {
    fn has_index(&self) -> bool {
        match self {
            Self::Element => false,
            Self::Index => true,
            Self::Pair(pair) => pair.0.has_index() || pair.1.has_index(),
        }
    }

    fn bind(&self, pat: &Pat, out: &mut Vec<Ident>) {
        match (self, pat) {
            (Self::Pair(pair), Pat::Tuple(t)) => {
                // In a pair, `..` stands for zero fields if both fields are explicit.
                let mut fields = t.elems.iter().filter(|p| t.elems.len() <= 2 || !matches!(p, Pat::Rest(_)));
                if let (Some(a), Some(b)) = (fields.next(), fields.next()) {
                    pair.0.bind(a, out);
                    pair.1.bind(b, out);
                }
            }
            (_, Pat::Reference(p)) => self.bind(&p.pat, out),
            (_, Pat::Paren(p)) => self.bind(&p.pat, out),
            (_, Pat::Type(p)) => self.bind(&p.pat, out),
            (_, Pat::Ident(p)) if self.has_index() => {
                if let Some((_, inner)) = &p.subpat {
                    self.bind(inner, out);
                }
            }
            // One name for an entire enumerated pair could read either field.
            _ if self.has_index() => {}
            _ => out.extend(bindings(pat)),
        }
    }
}

/// A map over indices can yield data instead. Inspect only the returned value:
/// reading an array earlier in the block does not make a returned index an element.
fn mapped_value(expr: &Expr) -> Item {
    match expr {
        Expr::Index(_) => Item::Element,
        Expr::Paren(p) => mapped_value(&p.expr),
        Expr::Reference(r) => mapped_value(&r.expr),
        Expr::Cast(c) => mapped_value(&c.expr),
        Expr::Block(b) => match b.block.stmts.last() {
            Some(syn::Stmt::Expr(tail, None)) => mapped_value(tail),
            _ => Item::Index,
        },
        Expr::Tuple(t) => {
            let mut fields = t.elems.iter();
            match (fields.next(), fields.next(), fields.next()) {
                (Some(a), Some(b), None) => Item::Pair(Box::new((mapped_value(a), mapped_value(b)))),
                _ => Item::Index,
            }
        }
        _ => Item::Index,
    }
}

/// Require an iterator source. In particular, `zip` and `map` alone also work on Option.
/// A terminal call such as `find` or `collect` ends the chain.
fn item(expr: &Expr) -> Option<Item> {
    match expr {
        Expr::Paren(p) => item(&p.expr),
        Expr::Range(_) => Some(Item::Index),
        Expr::MethodCall(m) => match m.method.to_string().as_str() {
            "into_iter" => Some(item(&m.receiver).unwrap_or(Item::Element)),
            "iter" | "iter_mut" | "windows" | "array_windows" | "chunks" | "chunks_mut" | "chunks_exact" | "chunks_exact_mut" | "rchunks"
            | "rchunks_mut" | "rchunks_exact" | "rchunks_exact_mut" => Some(Item::Element),
            "enumerate" => Some(Item::Pair(Box::new((Item::Index, item(&m.receiver)?)))),
            "zip" => Some(Item::Pair(Box::new((item(&m.receiver)?, item(m.args.first()?).unwrap_or(Item::Element))))),
            "copied" | "cloned" | "rev" | "take" | "skip" | "take_while" | "skip_while" | "step_by" | "cycle" | "chain" | "filter" | "inspect"
            | "peekable" | "fuse" | "by_ref" => item(&m.receiver),
            "map" | "filter_map" | "flat_map" | "flatten" | "map_while" | "scan" => {
                if !item(&m.receiver)?.has_index() {
                    Some(Item::Element)
                } else if m.method == "map"
                    && let Some(c) = closure_arg(m)
                {
                    Some(mapped_value(&c.body))
                } else {
                    Some(Item::Index)
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// A loop binds the same item that a closure on this iterator would receive.
pub(super) fn bind_loop(expr: &Expr, pat: &Pat, names: &mut Vec<Ident>) {
    if let Some(element) = item(expr) {
        element.bind(pat, names);
    }
}

fn closure_arg(call: &ExprMethodCall) -> Option<&ExprClosure> {
    let mut arg = call.args.last()?;
    while let Expr::Paren(p) = arg {
        arg = &p.expr;
    }
    let Expr::Closure(closure) = arg else {
        return None;
    };
    Some(closure)
}

/// The element names bound by the closure in the final argument of `call`.
pub(super) fn elements(call: &ExprMethodCall) -> Option<(&ExprClosure, Vec<Ident>)> {
    let closure = closure_arg(call)?;
    let skip = match call.method.to_string().as_str() {
        // The first parameter is an accumulator or state supplied by the caller.
        "fold" | "rfold" | "try_fold" | "try_rfold" | "scan" => 1,
        "map" | "filter_map" | "flat_map" | "map_while" | "filter" | "inspect" | "take_while" | "skip_while" | "for_each" | "try_for_each"
        | "find" | "rfind" | "find_map" | "any" | "all" | "position" | "rposition" | "partition" | "reduce" | "min_by" | "max_by" | "min_by_key"
        | "max_by_key" => 0,
        _ => return None,
    };
    let item = item(&call.receiver)?;
    let mut names = Vec::new();
    for pat in closure.inputs.iter().skip(skip) {
        item.bind(pat, &mut names);
    }
    Some((closure, names))
}
