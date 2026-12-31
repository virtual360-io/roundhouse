//! The attribute values of a HAML tag that only `runtime/gems/haml` takes apart, which the ruby family and Spinel load.

use crate::App;
use crate::diagnostic::Diagnostic;
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::Symbol;
use crate::ty::Ty;

pub(crate) fn used(app: &App) -> bool {
    let mut found = false;
    calls(app, &mut |_, _, _| found = true);
    found
}

pub(crate) fn refuse(app: &App, target: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    calls(app, &mut |call, name, args| {
        let taken_apart = match name {
            "haml_attrs" => entries(&args[0]).any(|(key, value)| match entries(value).next() {
                Some(_) => !matches!(key, Some("data" | "aria")) || entries(value).any(|(_, v)| is_list(v) || is_hash(v)),
                None => is_list(value) || is_hash(value) && !matches!((key, &*value.node), (Some("data" | "aria"), ExprNode::Hash { .. })),
            }),
            "haml_object" => true,
            "haml_merge" => entries(&args[0]).any(|(key, _)| matches!(key, Some("class" | "id"))) || !matches!(&*args[0].node, ExprNode::Hash { .. }),
            _ => is_list(&args[1]),
        };
        if taken_apart {
            out.push(Diagnostic::unsupported(
                call.span,
                Some(Symbol::from(target)),
                "haml attributes",
                "a record (`%li[loan]`), a list or a nested Hash as an attribute's value, or a class or an id beside a Hash not written out: only the ruby, jruby and spinel trees ship haml's rules for these",
            ));
        }
    });
    out
}

fn calls(app: &App, found: &mut impl FnMut(&Expr, &str, &[Expr])) {
    fn walk(e: &Expr, found: &mut impl FnMut(&Expr, &str, &[Expr])) {
        if let ExprNode::Send { recv: None, method, args, .. } = &*e.node
            && matches!((method.as_str(), args.len()), ("haml_attrs", 1) | ("haml_object", 1 | 2) | ("haml_merge" | "haml_class" | "haml_id", 2))
        {
            found(e, method.as_str(), args);
        }
        e.node.for_each_child(&mut |c| walk(c, found));
    }
    for view in &app.views {
        walk(&view.body, found);
    }
}

fn entries(hash: &Expr) -> impl Iterator<Item = (Option<&str>, &Expr)> {
    let pairs = match &*hash.node {
        ExprNode::Hash { entries, .. } => entries.as_slice(),
        _ => &[],
    };
    pairs.iter().map(|(key, value)| {
        let name = match &*key.node {
            ExprNode::Lit { value: Literal::Sym { value } } => Some(value.as_str()),
            ExprNode::Lit { value: Literal::Str { value } } => Some(value.as_str()),
            _ => None,
        };
        (name, value)
    })
}

fn is_list(e: &Expr) -> bool {
    matches!(&*e.node, ExprNode::Array { .. }) || matches!(e.ty, Some(Ty::Array { .. }))
}

fn is_hash(e: &Expr) -> bool {
    matches!(&*e.node, ExprNode::Hash { .. }) || matches!(e.ty, Some(Ty::Hash { .. }))
}
