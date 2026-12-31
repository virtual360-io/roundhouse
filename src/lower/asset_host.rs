//! Whether an app writes its assets on a host (`config.asset_host`, or `ActionController::Base.asset_host = …`): its trees ship
//! `runtime/spinel/asset_host.rb`, and its views build each asset tag as they render, since the host can depend on the request.

use crate::App;
use crate::expr::{Expr, ExprNode};

pub(crate) fn configured(app: &App) -> bool {
    app.rails_application.as_ref().is_some_and(|rails| rails.methods().any(|m| m.name.as_str() == "asset_host_setting"))
}

pub(crate) fn named(app: &App) -> bool {
    if configured(app) {
        return true;
    }
    let mut found = false;
    super::for_each_hook_body_ref(app, &mut |body| found = found || reads(body));
    found
        || app.test_modules.iter().any(|tm| {
            tm.setup.iter().chain(tm.tests.iter().map(|t| &t.body)).chain(tm.helpers.iter().map(|h| &h.body)).any(reads)
        })
}

/// `ActionController::Base.asset_host`, read or assigned.
fn reads(e: &Expr) -> bool {
    let mut found = matches!(&*e.node, ExprNode::Send { recv: Some(r), method, .. }
        if matches!(method.as_str(), "asset_host" | "asset_host=")
            && matches!(&*r.node, ExprNode::Const { path } if path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).eq(["ActionController", "Base"])));
    if let ExprNode::Assign { target: crate::expr::LValue::Attr { recv, name }, .. } = &*e.node {
        found = found || (name.as_str() == "asset_host" && matches!(&*recv.node, ExprNode::Const { path } if path.last().is_some_and(|p| p.as_str() == "Base")));
    }
    e.node.for_each_child(&mut |c| found = found || reads(c));
    found
}
