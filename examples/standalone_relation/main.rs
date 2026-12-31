//! Compile a closed, unscoped read. Only the model and the database
//! adapter are provided by the host. No application opts in implicitly.
use roundhouse::{
    Ty,
    emit::{diagnostics, rust},
    expr::{BoolOpKind, Expr, ExprNode as N, LValue, Literal},
    runtime_src::parse_library_with_rbs,
};

const SOURCE: &str = include_str!("../../runtime/ruby/active_record/relation.rb");
const CONTRACT: &str = include_str!("../../runtime/contracts/active_record.rbs");
pub const METHODS: &str = "
    initialize _start_lists spawn share_lists where where_args! add_condition
    substitute_binds bound_text push_where_cols own_wheres copy_string_list copy_bool_list copy_cols_list
    ordered_spawn unloaded_spawn order_sql! own_orders key_order
    first first_row row_at one_row to_a load_records unload_records
    select_sql_with projected_sql append_ordered_window cte_prefix from_source
    quoted_table append_join_where rendered_joins append_group_having
";

fn field(e: &Expr) -> &str {
    if let N::Ivar { name } = &*e.node { name.as_str() } else { "" }
}
fn local(e: &Expr) -> &str {
    if let N::Var { name, .. } = &*e.node { name.as_str() } else { "" }
}

// A false right operand can only eliminate a pure left operand.
// Here the two guards are !negate and args.length == 1.
fn pure_guard(e: &Expr) -> bool {
    let N::Send { recv: Some(r), method, args, block: None, .. } = &*e.node else { return false };
    match method.as_str() {
        "!" => local(r) == "negate" && args.is_empty(),
        "==" => {
            matches!(r.node.as_ref(),N::Send{recv:Some(a),method,args,block:None,..} if local(a)=="args" && method.as_str()=="length" && args.is_empty())
                && matches!(args.as_slice(),[n] if matches!(n.node.as_ref(),N::Lit{value:Literal::Int{..}}))
        }
        _ => false,
    }
}

// Facts about this one library instantiation. The only constructor is
// unscoped, the model has no STI or associations, and the only builder
// takes a string and integer binds. No query text or row values are known.
fn known(e: &Expr) -> Option<bool> {
    match &*e.node {
        N::Lit { value: Literal::Bool { value } } => Some(*value),
        N::Var { name, .. } if matches!(name.as_str(), "scoped" | "empty_in") => Some(false),
        N::Ivar { name } if matches!(name.as_str(), "null" | "readonly") => Some(false),
        N::BoolOp { op, left, right, .. } => match (op, known(left), known(right)) {
            (BoolOpKind::And, Some(false), _) => Some(false),
            (BoolOpKind::And, _, Some(false)) if pure_guard(left) => Some(false),
            (BoolOpKind::And, Some(true), v) => v,
            (BoolOpKind::Or, Some(true), _) => Some(true),
            (BoolOpKind::Or, Some(false), v) => v,
            _ => None,
        },
        N::Send { recv: Some(r), method, args, .. } => match method.as_str() {
            "nil?"
                if matches!(field(r), "select_sql" | "from" | "offset")
                    || matches!(local(r), "scope" | "owner" | "src") =>
            {
                Some(true)
            }
            "nil?" if local(r) == "condition" => Some(false),
            "empty?" if local(r) == "names" => Some(true),
            "is_a?"
                if matches!(local(r), "condition" | "value" | "first")
                    && matches!(args.as_slice(),[t] if matches!(&*t.node,N::Const{path} if path.last().is_some_and(|id|matches!(id.as_str(),"Set"|"Hash"|"Array"|"Relation")))) =>
            {
                Some(false)
            }
            "!" => known(r).map(|v| !v),
            "==" if field(r) == "lock_clause"
                && matches!(args.as_slice(),[v] if matches!(&*v.node,N::Lit{value:Literal::Str{value}} if value.is_empty())) =>
            {
                Some(true)
            }
            "==" | ">"
                if matches!(&*r.node,N::Send{recv:Some(items),method,..} if method.as_str()=="length" && field(items)=="includes")
                    && matches!(args.as_slice(),[v] if matches!(*v.node,N::Lit{value:Literal::Int{value:0}})) =>
            {
                Some(method.as_str() == "==")
            }
            _ => None,
        },
        _ => None,
    }
}

fn unused_probe(e: &Expr) -> bool {
    match e.node.as_ref() {
        N::Assign { target: LValue::Ivar { name }, value } => {
            name.as_str() == "list_seeds" && field(value) == "scope_attributes"
        }
        N::Assign { target: LValue::Var { name, .. }, value } => match (name.as_str(), value.node.as_ref()) {
            ("scope", N::Lit { value: Literal::Nil }) => true,
            ("owner", _) => field(value) == "inverse_owner",
            ("name", _) => field(value) == "inverse_name",
            ("src", _) => field(value) == "from",
            ("names", N::Send { recv: Some(r), method, args, block: None, .. }) => {
                field(r) == "model" && method.as_str() == "_sti_type_names" && args.is_empty()
            }
            ("first", N::Send { recv: Some(r), method, args, block: None, .. }) => {
                local(r) == "args"
                    && method.as_str() == "[]"
                    && matches!(args.as_slice(),[n] if matches!(*n.node,N::Lit{value:Literal::Int{value:0}}))
            }
            _ => false,
        },
        N::Send { recv: Some(r), method, args, .. } => {
            method.as_str() == "each" && args.is_empty() && field(r) == "annotations"
        }
        N::Lit { value: Literal::Nil } => true,
        _ => false,
    }
}

fn specialize(e: &mut Expr) {
    if let N::If { cond, then_branch, else_branch } = &*e.node
        && let Some(v) = known(cond)
    {
        *e = if v { then_branch.clone() } else { else_branch.clone() };
        specialize(e);
        return;
    }
    if matches!(*e.node, N::BoolOp { .. })
        && let Some(value) = known(e)
    {
        *e.node = N::Lit { value: Literal::Bool { value } };
        e.ty = Some(Ty::Bool);
        return;
    }
    if let N::Seq { exprs } = &mut *e.node {
        // Discard the scope, STI and association setup for this fixture.
        // Positional integers also preclude the named-bind hash probe.
        let mut i = 0;
        while i < exprs.len() {
            specialize(&mut exprs[i]);
            if matches!(*exprs[i].node, N::Return { .. }) {
                exprs.truncate(i + 1);
                break;
            }
            i += 1;
        }
        // A trailing nil is observable even when preceding work remains.
        if let Some(tail) = exprs.pop() {
            exprs.retain(|v| !unused_probe(v));
            exprs.push(tail);
        }
        return;
    }
    e.node.for_each_child_mut(&mut specialize);
    match &mut *e.node {
        N::Ivar { name } if name.as_str() == "table" => e.ty = Some(Ty::Str),
        N::Send { recv, method, args, .. } => {
            if matches!(method.as_str(), "_table_sql" | "_columns_sql" | "primary_key") {
                e.ty = Some(Ty::Str)
            }
            if method.as_str() == "clone" && recv.is_none() {
                *recv = Some(Expr::new(e.span, N::SelfRef))
            }
            // Copy borrowed inputs at owned parameter and list boundaries.
            for arg in args {
                if matches!(field(arg), "orders" | "table" | "wheres" | "where_cols" | "where_null")
                    || (method.as_str() == "<<" && local(arg) == "x")
                {
                    let old = arg.clone();
                    *arg.node = N::Send {
                        recv: Some(old),
                        method: "clone".into(),
                        args: vec![],
                        block: None,
                        parenthesized: true,
                    };
                }
            }
        }
        _ => {}
    }
}

// Keep fields used by the surviving bodies. An initializer for unused
// storage may still have effects, so remove only inert defaults.
fn collect_reads(e: &Expr, fields: &mut std::collections::BTreeSet<String>) {
    if let N::Ivar { name } = &*e.node {
        fields.insert(name.as_str().to_owned());
    }
    e.node.for_each_child(&mut |child| collect_reads(child, fields));
}

fn unused_default(e: &Expr, fields: &std::collections::BTreeSet<String>) -> bool {
    let N::Assign { target: LValue::Ivar { name }, value } = &*e.node else { return false };
    if fields.contains(name.as_str()) {
        return false;
    }
    match &*value.node {
        N::Lit { .. } | N::Ivar { .. } => true,
        N::Array { elements, .. } => elements.is_empty(),
        N::Hash { entries, .. } => entries.is_empty(),
        _ => false,
    }
}

pub fn compile() -> Result<String, String> {
    let sig = format!(
        "{}\n{CONTRACT}\n{}",
        include_str!("../../runtime/ruby/active_record/relation.rbs"),
        include_str!("read.rbs")
    );
    let mut relation =
        parse_library_with_rbs(SOURCE.as_bytes(), &sig, "runtime/ruby/active_record/relation.rb")?
            .into_iter()
            .find(|c| c.name.0.as_str() == "ActiveRecord::Relation")
            .ok_or("missing Relation")?;
    relation.retain_methods(|m| METHODS.split_whitespace().any(|k| k == m.name.as_str()));
    relation.retain_constants(|_| false);
    for name in METHODS.split_whitespace() {
        let mut definitions = relation.methods().filter(|m| m.name.as_str() == name);
        let Some(m) = definitions.next() else {
            return Err(format!("missing Relation#{name}"));
        };
        if definitions.next().is_some() || m.body.span.is_synthetic() {
            return Err(format!("expected a single source definition for Relation#{name}"));
        }
    }
    for m in relation.methods_mut() {
        if m.name.as_str() == "initialize" {
            m.params.truncate(1);
            let Some(Ty::Fn(f)) = &mut m.signature else { unreachable!() };
            f.params.truncate(1);
        }
        specialize(&mut m.body);
    }
    let mut fields = std::collections::BTreeSet::new();
    for m in relation.methods() {
        collect_reads(&m.body, &mut fields);
    }
    for m in relation.methods_mut() {
        if let N::Seq { exprs } = &mut *m.body.node {
            let discard_result = matches!(m.name.as_str(), "initialize" | "_start_lists" | "unload_records");
            let result = if discard_result { None } else { exprs.pop() };
            exprs.retain(|stmt| !unused_default(stmt, &fields));
            exprs.extend(result);
        }
    }
    let (code, ds) = diagnostics::scope(|| rust::emit_library_classes_with_imports(&[relation], CONTRACT));
    if !ds.is_empty() {
        return Err(format!("{ds:?}"));
    }
    code
}

#[cfg(not(test))]
fn main() -> Result<(), String> {
    print!("{}", compile()?);
    Ok(())
}

#[test]
fn specialization_keeps_effects_and_trailing_nil() {
    let source = b"class Probe
  def touch; true; end
  def guard; touch && false; end
  def tail; touch; nil; end
  def store; names = touch; nil; end
end";
    let sig = "class Probe
  def touch: () -> bool
  def guard: () -> bool
  def tail: () -> nil
  def store: () -> nil
end";
    let mut classes = parse_library_with_rbs(source, sig, "probe.rb").unwrap();
    for method in classes[0].methods_mut() {
        let original = method.body.clone();
        specialize(&mut method.body);
        assert_eq!(method.body, original, "{}", method.name);
    }
}
