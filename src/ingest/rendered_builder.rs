//! `render f` of a form's builder: Rails asks the builder for its partial's name, its class's without `Builder`, and
//! hands it over by that name, so it is read as `render("form", form: f)`.

use crate::app::App;
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::Symbol;
use crate::naming::snake_case;

pub(super) fn rewrite(app: &mut App) {
    for view in &mut app.views {
        write(&mut view.body, &mut Vec::new());
    }
}

/// The name the partial of `call`'s builder goes by, where its class is known.
fn partial(method: &str, args: &[Expr], outer: Option<String>) -> Option<String> {
    if !matches!(method, "form_with" | "form_for" | "fields_for" | "fields" | "simple_form_for" | "simple_fields_for") {
        return None;
    }
    let options = args.iter().filter_map(|a| match &*a.node {
        ExprNode::Hash { entries, .. } => Some(entries),
        _ => None,
    });
    let builder = options.flatten().find(|(k, _)| matches!(&*k.node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == "builder"));
    match builder.map(|(_, v)| &*v.node) {
        None => outer,
        Some(ExprNode::Const { path }) => snake_case(path.last()?.as_str()).strip_suffix("_builder").map(str::to_string),
        Some(_) => None,
    }
}

fn write(e: &mut Expr, builders: &mut Vec<(Symbol, Option<String>)>) {
    if let ExprNode::Send { recv: None, method, args, block: None, .. } = &mut *e.node
        && method.as_str() == "render"
        && let Some(ExprNode::Var { name, .. }) = args.first().map(|a| &*a.node)
        && let Some((_, Some(partial))) = builders.iter().rev().find(|(builder, _)| builder == name)
        && args.get(1).is_none_or(|locals| matches!(&*locals.node, ExprNode::Hash { .. }))
    {
        let span = args[0].span;
        let named = Expr::new(span, ExprNode::Lit { value: Literal::Str { value: partial.clone() } });
        let builder = std::mem::replace(&mut args[0], named);
        let local = (Expr::new(span, ExprNode::Lit { value: Literal::Sym { value: Symbol::from(partial.as_str()) } }), builder);
        match args.get_mut(1).map(|locals| &mut *locals.node) {
            Some(ExprNode::Hash { entries, .. }) => {
                // Not kept if given: Rails sets the object over a local of its name.
                entries.retain(|(k, _)| !matches!(&*k.node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == partial));
                entries.push(local);
            }
            _ => args.push(Expr::new(span, ExprNode::Hash { entries: vec![local], kwargs: true })),
        }
        return args.iter_mut().skip(1).for_each(|c| write(c, builders));
    }
    if let ExprNode::Lambda { .. } = &*e.node {
        return block_of(e, None, builders);
    }
    // Not every child alike: a block's receiver and arguments run outside it.
    if let ExprNode::Send { recv, method, args, block: Some(block), .. } = &mut *e.node
        && let ExprNode::Lambda { .. } = &*block.node
    {
        // A builder's own `fields_for` hands on its class.
        let outer = match recv.as_ref().map(|r| &*r.node) {
            Some(ExprNode::Var { name, .. }) => builders.iter().rev().find(|(builder, _)| builder == name).and_then(|(_, partial)| partial.clone()),
            Some(_) => None,
            None => Some("form".into()),
        };
        // Nor one a nested call names: the lowering builds the outer form's class there.
        let given = partial(method.as_str(), args, outer.clone()).filter(|given| recv.is_none() || outer.as_ref() == Some(given));
        recv.iter_mut().chain(args.iter_mut()).for_each(|c| write(c, builders));
        return block_of(block, given, builders);
    }
    e.node.for_each_child_mut(&mut |c| write(c, builders));
}

fn block_of(block: &mut Expr, given: Option<String>, builders: &mut Vec<(Symbol, Option<String>)>) {
    let ExprNode::Lambda { params, extra_params, rest_param, block_param, block_locals, body, .. } = &mut *block.node else { return };
    let known = builders.len();
    // Another binding of the name hides the builder.
    let named = params.iter().chain(rest_param.iter()).chain(block_param.iter()).chain(block_locals.iter());
    builders.extend(named.chain(extra_params.iter().map(|p| &p.name)).map(|name| (name.clone(), None)));
    if !params.is_empty() {
        builders[known].1 = given;
    }
    extra_params.iter_mut().filter_map(|p| p.default.as_mut()).for_each(|default| write(default, builders));
    write(body, builders);
    builders.truncate(known);
}
