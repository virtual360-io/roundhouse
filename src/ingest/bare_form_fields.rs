//! `text_field :book, :title, class: "k"` with no builder is what Rails' own `f.text_field :title, class: "k"` calls, so it
//! is read as `fields_for(:book, @book) { |f| f.text_field :title, class: "k" }`.

use crate::app::App;
use crate::det::HashSet;
use crate::expr::{Expr, ExprNode, InterpPart, Literal};
use crate::ident::{Symbol, VarId};

const BUILDER: &str = "rh_bare_field";

pub(super) fn rewrite(app: &mut App) {
    let mut assigned = HashSet::default();
    crate::lower::for_each_hook_body_ref(app, &mut |body| super::formless_fields::assigned_ivars(body, &mut assigned));
    app.views.iter().for_each(|view| super::formless_fields::assigned_ivars(&view.body, &mut assigned));
    let own: HashSet<Symbol> = app
        .library_classes
        .iter()
        .filter(|lc| lc.name.0.as_str().ends_with("Helper"))
        .flat_map(|lc| lc.methods().map(|m| m.name.clone()))
        .chain(app.helper_method_index.keys().chain(app.helper_method_declarers.keys()).cloned())
        .collect();
    for view in &mut app.views {
        write(&mut view.body, &assigned, &own);
    }
}

fn writes(e: &Expr) -> bool {
    let mut found = matches!(&*e.node, ExprNode::Assign { .. } | ExprNode::OpAssign { .. } | ExprNode::MultiAssign { .. });
    e.node.for_each_child(&mut |c| found = found || writes(c));
    found
}

fn write(e: &mut Expr, assigned: &HashSet<Symbol>, own: &HashSet<Symbol>) {
    e.node.for_each_child_mut(&mut |c| write(c, assigned, own));
    let span = e.span;
    let ExprNode::Send { recv: None, method, args, block, .. } = &mut *e.node else { return };
    // `collection_select` has a pass of its own, and a button or a `fields_for` takes no object's name.
    if own.contains(method)
        || matches!(method.as_str(), "submit" | "button" | "fields_for" | "collection_select")
        || crate::lower::view::classify_form_builder_method(method.as_str()).is_none()
        || args.len() < 2
    {
        return;
    }
    let at = |node: ExprNode| Expr::new(span, node);
    let plain = match &*args[0].node {
        ExprNode::Lit { value: Literal::Sym { value } } => Some(value.clone()),
        ExprNode::Lit { value: Literal::Str { value } } => Some(Symbol::from(value.as_str())),
        ExprNode::Lit { value: Literal::Nil } => Some(Symbol::from("")),
        _ => None,
    };
    let name = match &*args[0].node {
        _ if plain.as_ref().is_some_and(|name| name.as_str().is_empty()) => at(ExprNode::Lit { value: Literal::Str { value: String::new() } }),
        ExprNode::Lit { .. } | ExprNode::StringInterp { .. } => args[0].clone(),
        // `object_name.to_s` in Rails, where `fields_for` would take a record here for the object.
        _ => at(ExprNode::StringInterp { parts: vec![InterpPart::Expr { expr: args[0].clone() }] }),
    };
    // Rails reads `object:` in the options alone, and a select's choices or a check box's values may be Hashes too.
    let options = match method.as_str() {
        "select" | "time_zone_select" | "radio_button" => 3..4,
        "label" => 2..4,
        "collection_check_boxes" | "collection_checkboxes" | "collection_radio_buttons" => 5..6,
        "grouped_collection_select" => 7..8,
        _ => 2..3,
    };
    let is_object = |k: &Expr| matches!(&*k.node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == "object");
    let held = |arg: &Expr| match &*arg.node {
        ExprNode::Hash { entries, .. } => entries.iter().position(|(k, _)| is_object(k)),
        _ => None,
    };
    // Nor one of options worked out, which are read later.
    fn names_object(e: &Expr) -> bool {
        match &*e.node {
            ExprNode::Hash { entries, .. } => entries.iter().any(|(k, _)| matches!(&*k.node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == "object")),
            _ => {
                let mut found = false;
                e.node.for_each_child(&mut |c| found = found || names_object(c));
                found
            }
        }
    }
    if args.iter().take(options.end).skip(options.start).any(|arg| !matches!(&*arg.node, ExprNode::Hash { .. }) && names_object(arg)) {
        return;
    }
    let found = args.iter().enumerate().take(options.end).skip(options.start).find_map(|(at, arg)| held(arg).map(|entry| (at, entry)));
    // Not one read before what an argument ahead of it writes.
    if found.is_some() && args.iter().any(writes) {
        return;
    }
    let given = found.and_then(|(at, entry)| match &mut *args[at].node {
        ExprNode::Hash { entries, .. } => Some(entries.remove(entry).1),
        _ => None,
    });
    // `book[]` is numbered by `@book`.
    let page = plain.map(|name| Symbol::from(name.as_str().trim_end_matches("[]"))).filter(|name| assigned.contains(name)).map(|name| at(ExprNode::Ivar { name }));
    let record = given
        .filter(|given| !crate::lower::view::is_falsy_lit(given))
        .map(|given| match page.clone() {
            // Rails reads the page's own for an object that is nil as well.
            Some(page) if !matches!(&*given.node, ExprNode::Lit { .. } | ExprNode::SelfRef) => at(ExprNode::BoolOp {
                op: crate::expr::BoolOpKind::Or,
                surface: Default::default(),
                left: given,
                right: page,
            }),
            _ => given,
        })
        .or(page);
    let field = at(ExprNode::Send {
        recv: Some(at(ExprNode::Var { id: VarId(0), name: Symbol::from(BUILDER) })),
        method: method.clone(),
        args: args[1..].to_vec(),
        block: block.take(),
        parenthesized: true,
    });
    let block = at(ExprNode::Lambda {
        params: vec![Symbol::from(BUILDER)],
        rest_param: None,
        extra_params: vec![],
        block_param: None,
        block_locals: vec![],
        body: field,
        block_style: Default::default(),
    });
    *e = at(ExprNode::Send {
        recv: None,
        method: Symbol::from("fields_for"),
        args: std::iter::once(name).chain(record).collect(),
        block: Some(block),
        parenthesized: true,
    });
}
