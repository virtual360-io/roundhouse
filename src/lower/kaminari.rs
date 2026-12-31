//! `Kaminari.paginate_array(list)`: a page of a loaded Array, over `runtime/gems/kaminari`, on the Ruby family and Spinel.
//!
//! Not modeled, so reported: `max_paginates_per`, and the Array methods that write (`<<`, `concat`). As in the
//! relation's `page`, `max_per_page` and `max_pages` are not read. `is_a?(Array)` is false, where the gem's class is one.

use crate::App;
use crate::expr::{Expr, ExprNode};

pub(crate) const ARRAY: &str = "Kaminari::PaginatableArray";

pub(crate) fn locked(app: &App) -> bool {
    app.gem_lock
        .as_ref()
        .is_some_and(|lock| lock.has("kaminari") || lock.has("kaminari-core"))
}

pub(crate) fn called(app: &App) -> bool {
    fn names(e: &Expr) -> bool {
        let mut found = matches!(&*e.node, ExprNode::Const { path } if path.iter().find(|p| !p.as_str().is_empty()).is_some_and(|p| p.as_str() == "Kaminari"));
        e.node.for_each_child(&mut |c| found = found || names(c));
        found
    }
    let mut found = false;
    if locked(app) {
        super::for_each_emit_body_ref(app, &mut |body| found = found || names(body));
    }
    found
}
