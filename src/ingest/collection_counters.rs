//! `<%= render partial: "book", collection: @books %>` where `_book` reads `book_counter`, the element's place: given a
//! local of the name, whose value the collection's loop puts in the place of what is written here.

use crate::app::App;
use crate::det::{HashMap, HashSet};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::Symbol;

pub(super) fn rewrite(app: &mut App) {
    let mut readers: HashMap<String, HashSet<Symbol>> = HashMap::default();
    for view in app.views.iter().filter(|v| v.strict_locals.is_none()) {
        let mut names = HashSet::default();
        counters(&view.body, &mut names);
        if !names.is_empty() {
            readers.entry(view.name.as_str().to_string()).or_default().extend(names);
        }
    }
    if readers.is_empty() {
        return;
    }
    for view in &mut app.views {
        let dir = view.name.as_str().rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
        write(&mut view.body, &dir, &readers);
    }
}

fn counters(e: &Expr, out: &mut HashSet<Symbol>) {
    match &*e.node {
        ExprNode::Var { name, .. } if name.as_str().ends_with("_counter") => _ = out.insert(name.clone()),
        ExprNode::Send { recv: None, method, args, block: None, .. } if args.is_empty() && method.as_str().ends_with("_counter") => {
            out.insert(method.clone());
        }
        _ => {}
    }
    e.node.for_each_child(&mut |c| counters(c, out));
}

fn key(k: &Expr) -> &str {
    match &*k.node {
        ExprNode::Lit { value: Literal::Sym { value } } => value.as_str(),
        _ => "",
    }
}

fn write(e: &mut Expr, dir: &str, readers: &HashMap<String, HashSet<Symbol>>) {
    e.node.for_each_child_mut(&mut |c| write(c, dir, readers));
    let span = e.span;
    let ExprNode::Send { recv: None, method, args, block: None, .. } = &mut *e.node else { return };
    let ("render", [options]) = (method.as_str(), args.as_mut_slice()) else { return };
    let ExprNode::Hash { entries, .. } = &mut *options.node else { return };
    let text = |name: &str| {
        entries.iter().find(|(k, _)| key(k) == name).and_then(|(_, v)| match &*v.node {
            ExprNode::Lit { value: Literal::Sym { value } } => Some(value.as_str().to_string()),
            ExprNode::Lit { value: Literal::Str { value } } => Some(value.clone()),
            _ => None,
        })
    };
    let Some(partial) = text("partial") else { return };
    let (folder, base) = partial.rsplit_once('/').unwrap_or((dir, partial.as_str()));
    let counter = Symbol::from(format!("{}_counter", text("as").as_deref().unwrap_or(base)));
    // Not one with `cached:`, whose misses are rendered in a loop of their own.
    if !readers.get(&format!("{folder}/_{base}")).is_some_and(|names| names.contains(&counter))
        || !entries.iter().any(|(k, _)| key(k) == "collection")
        || !entries.iter().all(|(k, _)| matches!(key(k), "partial" | "collection" | "as" | "locals"))
    {
        return;
    }
    let node = |node: ExprNode| Expr::new(span, node);
    let sym = |name: Symbol| node(ExprNode::Lit { value: Literal::Sym { value: name } });
    let place = (sym(counter.clone()), node(ExprNode::Lit { value: Literal::Int { value: 0 } }));
    match entries.iter_mut().find(|(k, _)| key(k) == "locals").map(|(_, v)| &mut *v.node) {
        Some(ExprNode::Hash { entries, .. }) if entries.iter().any(|(k, _)| key(k) == counter.as_str()) => {}
        Some(ExprNode::Hash { entries, .. }) => entries.push(place),
        Some(_) => {}
        None => entries.push((sym(Symbol::from("locals")), node(ExprNode::Hash { entries: vec![place], kwargs: false }))),
    }
}
