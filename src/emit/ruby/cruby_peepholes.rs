//! CRuby-only AST peepholes, loop fusions, constant-regexp prefilters,
//! per-request pure class-method memoization, and zero-Time DB timestamp
//! ISO-8601/JSON lowerings.
//!
//! Runs ONLY on the CRuby target (`cruby == true`); Spinel and strict targets
//! keep their shared IR untouched.

use crate::App;
use crate::det::{HashMap, HashSet};
use crate::dialect::{LibraryClass, MethodDef, MethodReceiver};
use crate::expr::{BoolOpKind, Expr, ExprNode, InterpPart, LValue, Literal};
use crate::ident::{ClassId, Symbol};
use crate::span::Span;
use crate::ColumnType;
use crate::ty::Ty;

/// Collect `(ModelClassId -> Set<synthetic_datetime_col>)` for every model
/// whose datetime/time columns use the synthesized `@<col>_raw` reader (no
/// hand-written override on the model class).
pub(super) fn collect_model_datetime_columns(app: &App) -> HashMap<ClassId, HashSet<Symbol>> {
    let mut out: HashMap<ClassId, HashSet<Symbol>> = HashMap::default();
    for model in &app.models {
        let Some(table) = app.schema.tables.get(&model.table.0) else { continue };
        let user_methods: HashSet<&str> = model
            .methods()
            .filter(|m| m.receiver == MethodReceiver::Instance)
            .map(|m| m.name.as_str())
            .collect();
        let mut cols = HashSet::default();
        for col in &table.columns {
            if matches!(col.col_type, ColumnType::DateTime | ColumnType::Time)
                && !user_methods.contains(col.name.as_str())
            {
                cols.insert(col.name.clone());
            }
        }
        if !cols.is_empty() {
            out.insert(model.name.clone(), cols);
        }
    }
    out
}

/// Apply all CRuby peepholes to a slice of lowered classes (models, controllers,
/// or library classes).
pub(super) fn apply(
    lcs: &mut [LibraryClass],
    app: &App,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    is_models: bool,
) {
    let model_names: HashSet<&str> = app.models.iter().map(|m| m.name.0.as_str()).collect();
    for lc in lcs.iter_mut() {
        let regex_consts = collect_regex_constants(lc);
        let norm_methods = collect_strip_downcase_class_methods(lc);
        let own_dt_cols = model_dt_cols.get(&lc.name);
        let is_ar_model = is_models || model_names.contains(lc.name.0.as_str());

        for method in &mut lc.methods {
            let uses_last_match = expr_reads_last_match(&method.body);
            rewrite_peepholes(
                &mut method.body,
                &regex_consts,
                &norm_methods,
                model_dt_cols,
                if method.receiver == MethodReceiver::Instance { own_dt_cols } else { None },
                uses_last_match,
                false,
            );
        }

        if !is_ar_model && !lc.is_module {
            memoize_pure_scan_class_methods(lc);
        }
    }
}

/// A resolved constant regexp pattern and its regex option flags.
#[derive(Clone)]
struct ResolvedRegex {
    source: String,
    case_insensitive: bool,
    extended: bool,
}

/// Required literal prefilter extracted from a `ResolvedRegex`.
#[derive(Clone)]
struct RegexPrefilter {
    exact: Option<String>,
    ci_pattern: Option<String>,
}

fn collect_regex_constants(lc: &LibraryClass) -> HashMap<String, RegexPrefilter> {
    let mut resolved: HashMap<String, ResolvedRegex> = HashMap::default();
    let cls_prefix = format!("{}::", lc.name.0.as_str());
    for (name, val) in &lc.constants {
        if let Some(rr) = resolve_regex_expr(val, &resolved, &cls_prefix) {
            resolved.insert(name.as_str().to_string(), rr);
        }
    }
    let mut out = HashMap::default();
    for (name, rr) in &resolved {
        if let Some(pf) = extract_prefilter(rr) {
            out.insert(name.clone(), pf.clone());
            out.insert(format!("{cls_prefix}{name}"), pf);
        }
    }
    out
}

fn unwrap_freeze(mut e: &Expr) -> &Expr {
    while let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*e.node {
        if method.as_str() == "freeze" && args.is_empty() {
            e = r;
        } else {
            break;
        }
    }
    e
}

fn resolve_regex_expr(
    e: &Expr,
    known: &HashMap<String, ResolvedRegex>,
    cls_prefix: &str,
) -> Option<ResolvedRegex> {
    let e = unwrap_freeze(e);
    match &*e.node {
        ExprNode::Lit { value: Literal::Regex { pattern, flags } } => Some(ResolvedRegex {
            source: pattern.clone(),
            case_insensitive: flags.contains('i'),
            extended: flags.contains('x'),
        }),
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "new"
                && matches!(&*r.node, ExprNode::Const { path } if path.len() == 1 && path[0].as_str() == "Regexp")
                && !args.is_empty()
                && args.len() <= 2 =>
        {
            let source = resolve_regex_source_str(&args[0], known, cls_prefix)?;
            let flags_int = if args.len() == 2 {
                match &*args[1].node {
                    ExprNode::Lit { value: Literal::Int { value } } => *value,
                    _ => return None,
                }
            } else {
                0
            };
            Some(ResolvedRegex {
                source,
                case_insensitive: (flags_int & 1) != 0,
                extended: (flags_int & 2) != 0,
            })
        }
        _ => None,
    }
}

fn resolve_regex_source_str(
    e: &Expr,
    known: &HashMap<String, ResolvedRegex>,
    cls_prefix: &str,
) -> Option<String> {
    let e = unwrap_freeze(e);
    match &*e.node {
        ExprNode::Lit { value: Literal::Str { value } } => Some(value.clone()),
        ExprNode::StringInterp { parts } => {
            let mut out = String::new();
            for p in parts {
                match p {
                    InterpPart::Text { value } => out.push_str(value),
                    InterpPart::Expr { expr } => {
                        let part = resolve_regex_source_part(expr, known, cls_prefix)?;
                        out.push_str(&part);
                    }
                }
            }
            Some(out)
        }
        _ => resolve_regex_source_part(e, known, cls_prefix),
    }
}

fn resolve_regex_source_part(
    e: &Expr,
    known: &HashMap<String, ResolvedRegex>,
    cls_prefix: &str,
) -> Option<String> {
    if let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*e.node
        && method.as_str() == "source"
        && args.is_empty()
        && let ExprNode::Const { path } = &*r.node
    {
        let joined = path.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("::");
        let stripped = joined.strip_prefix(cls_prefix).unwrap_or(&joined);
        if let Some(rr) = known.get(stripped) {
            return Some(rr.source.clone());
        }
    }
    None
}

/// Extract conservative required literal substrings from top-level concatenated
/// segments of a regex pattern (never crossing top-level `|`, groups `(...)`,
/// char classes `[...]`, or zero-possible quantifiers `?`, `*`, `{0,...}`).
fn extract_prefilter(rr: &ResolvedRegex) -> Option<RegexPrefilter> {
    let bytes = rr.source.as_bytes();
    let n = bytes.len();
    // Bail out on top-level alternation `|`.
    let mut i = 0;
    let mut depth = 0usize;
    let mut in_class = false;
    while i < n {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if rr.extended && !in_class && b == b'#' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if in_class {
            if b == b'[' && i + 1 < n && matches!(bytes[i + 1], b':' | b'=' | b'.') {
                let delim = bytes[i + 1];
                i += 2;
                while i + 1 < n && !(bytes[i] == delim && bytes[i + 1] == b']') {
                    i += 1;
                }
                i = (i + 2).min(n);
                continue;
            }
            if b == b']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'[' => {
                in_class = true;
                // Leading `]` (or `^]`) inside a character class is literal, not the closing bracket.
                if i + 1 < n && bytes[i + 1] == b'^' {
                    i += 1;
                }
                if i + 1 < n && bytes[i + 1] == b']' {
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 => return None,
            _ => {}
        }
        i += 1;
    }

    // Collect required top-level literal runs.
    let mut runs: Vec<String> = Vec::new();
    let mut cur = String::new();
    i = 0;
    while i < n {
        let b = bytes[i];
        if rr.extended && matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
            continue;
        }
        if rr.extended && b == b'#' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'[' {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            i += 1;
            if i < n && bytes[i] == b'^' {
                i += 1;
            }
            if i < n && bytes[i] == b']' {
                i += 1;
            }
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'[' && i + 1 < n && matches!(bytes[i + 1], b':' | b'=' | b'.') {
                    let delim = bytes[i + 1];
                    i += 2;
                    while i + 1 < n && !(bytes[i] == delim && bytes[i + 1] == b']') {
                        i += 1;
                    }
                    i = (i + 2).min(n);
                } else if bytes[i] == b']' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            i = skip_quantifier(bytes, i);
            continue;
        }
        if b == b'(' {
            // Decline prefilter extraction if the pattern uses inline option
            // modifiers (`(?i)`, `(?-i)`, `(?m:...)`, etc.) which can alter
            // case sensitivity or whitespace handling outside the group.
            if i + 2 < n
                && bytes[i + 1] == b'?'
                && matches!(bytes[i + 2], b'i' | b'm' | b'x' | b'a' | b'd' | b'u' | b'-')
            {
                return None;
            }
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            let mut d = 1usize;
            let mut cls = false;
            i += 1;
            while i < n && d > 0 {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if cls {
                    if bytes[i] == b']' {
                        cls = false;
                    }
                } else {
                    match bytes[i] {
                        b'[' => cls = true,
                        b'(' => d += 1,
                        b')' => d -= 1,
                        _ => {}
                    }
                }
                i += 1;
            }
            i = skip_quantifier(bytes, i);
            continue;
        }
        if matches!(b, b'.' | b'^' | b'$' | b'*' | b'+' | b'?' | b'{' | b'}' | b')') {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            i += 1;
            continue;
        }
        // Single literal atom (escaped punctuation or plain ASCII byte).
        let (ch, next_i) = if b == b'\\' {
            if i + 1 >= n {
                break;
            }
            let esc = bytes[i + 1];
            if matches!(esc, b'.' | b'/' | b':' | b'-' | b'_' | b'@' | b'#' | b'!' | b'?' | b'+' | b'*' | b'(' | b')' | b'[' | b']') {
                (esc as char, i + 2)
            } else if matches!(esc, b'x' | b'u' | b'c' | b'C' | b'M' | b'p' | b'P' | b'k' | b'g' | b'0'..=b'9') {
                // Multi-byte escape with operands (e.g. `\x61`, `\u{61}`, `\p{Word}`,
                // `\k<name>`, octal): decline extraction rather than reading its
                // operand bytes as literal text.
                return None;
            } else {
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
                i += 2;
                i = skip_quantifier(bytes, i);
                continue;
            }
        } else if b.is_ascii() {
            (b as char, i + 1)
        } else {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            i += 1;
            continue;
        };

        // Check if this single atom is made optional by `?`, `*`, or `{0,...}`.
        let optional = next_i < n
            && (bytes[next_i] == b'?'
                || bytes[next_i] == b'*'
                || (bytes[next_i] == b'{' && next_i + 1 < n && bytes[next_i + 1] == b'0'));
        if optional {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            i = skip_quantifier(bytes, next_i);
        } else {
            cur.push(ch);
            let after_q = skip_quantifier(bytes, next_i);
            if after_q != next_i {
                runs.push(std::mem::take(&mut cur));
            }
            i = after_q;
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }

    // Pick best case-invariant substring (no ASCII letters, length >= 2, e.g. `"://"`)
    // and best longer literal substring (length >= 4, e.g. `"github.com/"` or `"/pull/"`).
    let mut best_exact: Option<String> = None;
    let mut best_ci: Option<String> = None;

    for run in &runs {
        if !rr.case_insensitive {
            if run.len() >= 3 && best_exact.as_ref().is_none_or(|b| run.len() > b.len()) {
                best_exact = Some(run.clone());
            }
        } else {
            // Extract longest case-invariant (non-alphabetic) sub-slice inside `run` (e.g. "://").
            let mut non_alpha = String::new();
            for ch in run.chars() {
                if !ch.is_ascii_alphabetic() {
                    non_alpha.push(ch);
                } else {
                    if non_alpha.len() >= 2 && best_exact.as_ref().is_none_or(|b| non_alpha.len() > b.len()) {
                        best_exact = Some(non_alpha.clone());
                    }
                    non_alpha.clear();
                }
            }
            if non_alpha.len() >= 2 && best_exact.as_ref().is_none_or(|b| non_alpha.len() > b.len()) {
                best_exact = Some(non_alpha);
            }
            if run.len() >= 4 && best_ci.as_ref().is_none_or(|b| run.len() > b.len()) {
                best_ci = Some(run.clone());
            }
        }
    }

    if best_exact.is_none() && best_ci.is_none() {
        return None;
    }
    let ci_pattern = best_ci.map(|s| escape_regex_literal(&s));
    Some(RegexPrefilter { exact: best_exact, ci_pattern })
}

fn skip_quantifier(bytes: &[u8], mut i: usize) -> usize {
    let n = bytes.len();
    if i < n && matches!(bytes[i], b'?' | b'*' | b'+') {
        i += 1;
        if i < n && matches!(bytes[i], b'?' | b'+') {
            i += 1;
        }
    } else if i < n && bytes[i] == b'{' {
        let mut j = i + 1;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b',') {
            j += 1;
        }
        if j < n && bytes[j] == b'}' {
            i = j + 1;
            if i < n && matches!(bytes[i], b'?' | b'+') {
                i += 1;
            }
        }
    }
    i
}

fn escape_regex_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        if matches!(ch, '.' | '/' | '\\' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Detect trivial class methods like `def self.normalize_tag(tag); return "" unless tag.is_a?(String); tag.strip.downcase; end`
/// whose behavior on String inputs is identically `x.strip.downcase`.
fn collect_strip_downcase_class_methods(lc: &LibraryClass) -> HashSet<String> {
    let mut out = HashSet::default();
    for m in &lc.methods {
        if m.receiver != MethodReceiver::Class || m.params.len() != 1 || m.block_param.is_some() {
            continue;
        }
        let param = m.params[0].name.as_str();
        if is_strip_downcase_method_body(&m.body, param) {
            out.insert(m.name.as_str().to_string());
        }
    }
    out
}

fn is_strip_downcase_expr(e: &Expr, var: &str) -> bool {
    let ExprNode::Send { recv: Some(r1), method: m1, args: a1, block: None, .. } = &*e.node else {
        return false;
    };
    if m1.as_str() != "downcase" || !a1.is_empty() {
        return false;
    }
    let ExprNode::Send { recv: Some(r2), method: m2, args: a2, block: None, .. } = &*r1.node else {
        return false;
    };
    if m2.as_str() != "strip" || !a2.is_empty() {
        return false;
    }
    match &*r2.node {
        ExprNode::Var { name, .. } => name.as_str() == var,
        ExprNode::Send { recv: Some(r3), method: m3, args: a3, block: None, .. }
            if m3.as_str() == "to_s" && a3.is_empty() =>
        {
            matches!(&*r3.node, ExprNode::Var { name, .. } if name.as_str() == var)
        }
        _ => false,
    }
}

fn is_strip_downcase_method_body(body: &Expr, param: &str) -> bool {
    if is_strip_downcase_expr(body, param) {
        return true;
    }
    if let ExprNode::Seq { exprs } = &*body.node
        && exprs.len() == 2
        && is_strip_downcase_expr(&exprs[1], param)
    {
        // Guard form: `return "" unless param.is_a?(String)` -> lowered to
        // `if param.is_a?(String); nil; else; return ""; end`
        if let ExprNode::If { cond, then_branch, else_branch } = &*exprs[0].node
            && matches!(&*then_branch.node, ExprNode::Lit { value: Literal::Nil })
            && matches!(
                &*else_branch.node,
                ExprNode::Return { value }
                    if matches!(&*value.node, ExprNode::Lit { value: Literal::Str { value } } if value.is_empty())
            )
            && let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*cond.node
            && method.as_str() == "is_a?"
            && args.len() == 1
            && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == param)
            && matches!(&*args[0].node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "String"))
        {
            return true;
        }
    }
    false
}

fn expr_reads_last_match(e: &Expr) -> bool {
    match &*e.node {
        ExprNode::Send { recv: Some(r), method, .. }
            if method.as_str() == "last_match"
                && matches!(&*r.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "Regexp")) =>
        {
            return true;
        }
        ExprNode::Var { name, .. }
            if matches!(name.as_str(), "$~" | "$&" | "$`" | "$'" | "$+" | "$1" | "$2" | "$3" | "$4" | "$5") =>
        {
            return true;
        }
        _ => {}
    }
    let mut found = false;
    e.node.for_each_child(&mut |c| found |= expr_reads_last_match(c));
    found
}

fn block_has_include_prefilter(body: &Expr) -> bool {
    let ExprNode::Seq { exprs } = &*body.node else { return false };
    exprs.iter().any(|st| {
        let mut found = false;
        fn walk(e: &Expr, found: &mut bool) {
            if let ExprNode::Send { method, .. } = &*e.node
                && method.as_str() == "include?"
            {
                *found = true;
                return;
            }
            e.node.for_each_child(&mut |c| walk(c, found));
        }
        walk(st, &mut found);
        found
    })
}

fn rewrite_peepholes(
    e: &mut Expr,
    regex_consts: &HashMap<String, RegexPrefilter>,
    norm_methods: &HashSet<String>,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&HashSet<Symbol>>,
    uses_last_match: bool,
    inside_prefiltered_block: bool,
) {
    let next_prefiltered = match &*e.node {
        ExprNode::Lambda { body, .. } => inside_prefiltered_block || block_has_include_prefilter(body),
        _ => inside_prefiltered_block,
    };

    // Rewrite JsonRender.encode / encode_escaped direct Hash literal timestamp leaves first.
    rewrite_json_render_hash_timestamps(e, model_dt_cols, own_dt_cols);

    // Bottom-up walk over children first.
    e.node.for_each_child_mut(&mut |child| {
        rewrite_peepholes(
            child,
            regex_consts,
            norm_methods,
            model_dt_cols,
            own_dt_cols,
            uses_last_match,
            next_prefiltered,
        );
    });

    // 1. First-present-line fusion.
    if try_fuse_first_present_line(e) {
        return;
    }

    // 2. Split + normalize + reject blank + uniq fusion.
    if try_fuse_split_normalized_uniq(e, norm_methods) {
        return;
    }

    // 2b. Constant `[Regexp, String|Proc]` rule-table `.reduce(init) { |cur, (pat, rep)| ... cur.sub(...) }` fusion.
    if try_fuse_sub_rules_reduce(e) {
        return;
    }

    // 3. Constant-regexp prefiltered scan (including zero-Enumerator `to_enum(:scan, RE).map { Regexp.last_match[0] }`).
    if !uses_last_match && try_prefilter_const_regex_scan(e, regex_consts, inside_prefiltered_block) {
        return;
    }

    // 4. Anchored literal-byte `.sub(/\A<char>+<rest>/, rep)` fast guard.
    if !uses_last_match && try_guard_anchored_sub(e) {
        return;
    }

    // 5. Zero-Time DB timestamp `.iso8601` / `.utc.iso8601` / safe-nav lowerings.
    try_lower_db_time_iso8601(e, model_dt_cols, own_dt_cols);
}

/// Fuse `<CONST_RULES>.reduce(<init>) { |cur, pair| pat, rep = pair; if rep.respond_to?(:call); cur.sub(pat) { rep.call(Regexp.last_match) }; else; cur.sub(pat, rep); end }`
/// into `ActiveSupport._rh_sub_rules_reduce(<init>, <CONST_RULES>)`.
fn try_fuse_sub_rules_reduce(e: &mut Expr) -> bool {
    let ExprNode::Send {
        recv: Some(rules_recv),
        method,
        args,
        block: Some(blk),
        ..
    } = &*e.node
    else {
        return false;
    };
    if !matches!(method.as_str(), "reduce" | "inject") || args.len() != 1 {
        return false;
    }
    if !matches!(&*rules_recv.node, ExprNode::Const { .. }) {
        return false;
    }
    let ExprNode::Lambda { params, body, .. } = &*blk.node else {
        return false;
    };
    if params.len() != 2 {
        return false;
    }
    let cur_var = params[0].as_str();
    let pair_var = params[1].as_str();
    let ExprNode::Seq { exprs } = &*body.node else {
        return false;
    };
    if exprs.len() != 2 {
        return false;
    }
    let ExprNode::MultiAssign { targets, value } = &*exprs[0].node else {
        return false;
    };
    if targets.len() != 2
        || !matches!(&*value.node, ExprNode::Var { name, .. } if name.as_str() == pair_var)
    {
        return false;
    }
    let (LValue::Var { name: pat_name, .. }, LValue::Var { name: rep_name, .. }) =
        (&targets[0], &targets[1])
    else {
        return false;
    };
    let pat_var = pat_name.as_str();
    let rep_var = rep_name.as_str();
    let ExprNode::If { cond, then_branch, else_branch } = &*exprs[1].node else {
        return false;
    };
    // cond: `rep.respond_to?(:call)`
    let cond_ok = matches!(
        &*cond.node,
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "respond_to?"
                && args.len() == 1
                && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == rep_var)
                && matches!(&*args[0].node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == "call")
    );
    if !cond_ok {
        return false;
    }
    // else: `cur.sub(pat, rep)`
    let else_ok = matches!(
        &*else_branch.node,
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "sub"
                && args.len() == 2
                && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == cur_var)
                && matches!(&*args[0].node, ExprNode::Var { name, .. } if name.as_str() == pat_var)
                && matches!(&*args[1].node, ExprNode::Var { name, .. } if name.as_str() == rep_var)
    );
    if !else_ok {
        return false;
    }
    // then: `cur.sub(pat) { rep.call(Regexp.last_match) }`
    let then_ok = match &*then_branch.node {
        ExprNode::Send { recv: Some(r), method, args, block: Some(sb), .. }
            if method.as_str() == "sub"
                && args.len() == 1
                && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == cur_var)
                && matches!(&*args[0].node, ExprNode::Var { name, .. } if name.as_str() == pat_var) =>
        {
            if let ExprNode::Lambda { params: sp, body: sbody, .. } = &*sb.node {
                sp.is_empty()
                    && matches!(
                        &*sbody.node,
                        ExprNode::Send { recv: Some(cr), method: cm, args: cargs, block: None, .. }
                            if cm.as_str() == "call"
                                && cargs.len() == 1
                                && matches!(&*cr.node, ExprNode::Var { name, .. } if name.as_str() == rep_var)
                                && matches!(
                                    &*cargs[0].node,
                                    ExprNode::Send { recv: Some(rr), method: rm, args: rargs, block: None, .. }
                                        if rm.as_str() == "last_match"
                                            && rargs.is_empty()
                                            && matches!(&*rr.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "Regexp"))
                                )
                    )
            } else {
                false
            }
        }
        _ => false,
    };
    if !then_ok {
        return false;
    }
    let span = e.span;
    let init_expr = args[0].clone();
    let rules_expr = rules_recv.clone();
    *e = make_active_support_call(span, "_rh_sub_rules_reduce", vec![init_expr, rules_expr]);
    true
}

fn is_present_call(expr: &Expr, var: &str) -> bool {
    match &*expr.node {
        // ActiveSupport.present?(x)
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "present?"
                && args.len() == 1
                && matches!(&*r.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "ActiveSupport"))
                && matches!(&*args[0].node, ExprNode::Var { name, .. } if name.as_str() == var) =>
        {
            true
        }
        // x.present?
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "present?"
                && args.is_empty()
                && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == var) =>
        {
            true
        }
        _ => false,
    }
}

fn is_blank_call(expr: &Expr, var: &str) -> bool {
    match &*expr.node {
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "blank?"
                && args.len() == 1
                && matches!(&*r.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "ActiveSupport"))
                && matches!(&*args[0].node, ExprNode::Var { name, .. } if name.as_str() == var) =>
        {
            true
        }
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "blank?"
                && args.is_empty()
                && matches!(&*r.node, ExprNode::Var { name, .. } if name.as_str() == var) =>
        {
            true
        }
        _ => false,
    }
}

fn try_fuse_first_present_line(e: &mut Expr) -> bool {
    let ExprNode::Send { recv: Some(find_recv), method: find_m, args: find_args, block: Some(find_blk), .. } =
        &*e.node
    else {
        return false;
    };
    if find_m.as_str() != "find" || !find_args.is_empty() {
        return false;
    }
    let ExprNode::Lambda { params: fparams, body: fbody, .. } = &*find_blk.node else {
        return false;
    };
    let [fp] = fparams.as_slice() else { return false };

    // Form A: `<src>.each_line.map { |x| x.strip }.find { |y| ActiveSupport.present?(y) }`
    if is_present_call(fbody, fp.as_str())
        && let ExprNode::Send { recv: Some(map_recv), method: map_m, args: map_args, block: Some(map_blk), .. } =
            &*find_recv.node
        && map_m.as_str() == "map"
        && map_args.is_empty()
        && let ExprNode::Lambda { params: mparams, body: mbody, .. } = &*map_blk.node
        && let [mp] = mparams.as_slice()
        && let ExprNode::Send { recv: Some(sr), method: sm, args: sa, block: None, .. } = &*mbody.node
        && sm.as_str() == "strip"
        && sa.is_empty()
        && matches!(&*sr.node, ExprNode::Var { name, .. } if name == mp)
        && let ExprNode::Send { recv: Some(el_recv), method: el_m, args: el_args, block: None, .. } =
            &*map_recv.node
        && matches!(el_m.as_str(), "each_line" | "lines")
        && el_args.is_empty()
    {
        let span = e.span;
        let src = el_recv.clone();
        *e = make_active_support_call(
            span,
            "_rh_first_present_line",
            vec![src, Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: true } })],
        );
        return true;
    }

    // Form B: `<src>.each_line.find { |x| ActiveSupport.present?(x.strip) }`
    let is_strip_present = match &*fbody.node {
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "present?"
                && args.len() == 1
                && matches!(&*r.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "ActiveSupport")) =>
        {
            matches!(
                &*args[0].node,
                ExprNode::Send { recv: Some(sr), method: sm, args: sa, block: None, .. }
                    if sm.as_str() == "strip" && sa.is_empty() && matches!(&*sr.node, ExprNode::Var { name, .. } if name == fp)
            )
        }
        ExprNode::Send { recv: Some(r), method, args, block: None, .. }
            if method.as_str() == "present?" && args.is_empty() =>
        {
            matches!(
                &*r.node,
                ExprNode::Send { recv: Some(sr), method: sm, args: sa, block: None, .. }
                    if sm.as_str() == "strip" && sa.is_empty() && matches!(&*sr.node, ExprNode::Var { name, .. } if name == fp)
            )
        }
        _ => false,
    };
    if is_strip_present
        && let ExprNode::Send { recv: Some(el_recv), method: el_m, args: el_args, block: None, .. } =
            &*find_recv.node
        && matches!(el_m.as_str(), "each_line" | "lines")
        && el_args.is_empty()
    {
        let span = e.span;
        let src = el_recv.clone();
        *e = make_active_support_call(
            span,
            "_rh_first_present_line",
            vec![src, Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: false } })],
        );
        return true;
    }
    false
}

fn try_fuse_split_normalized_uniq(e: &mut Expr, norm_methods: &HashSet<String>) -> bool {
    // `<src>.split("<c>").map { |t| t.strip.downcase OR norm(t) }.reject { |x| ActiveSupport.blank?(x) }.uniq`
    let ExprNode::Send { recv: Some(uniq_recv), method: uniq_m, args: uniq_args, block: None, .. } = &*e.node else {
        return false;
    };
    if uniq_m.as_str() != "uniq" || !uniq_args.is_empty() {
        return false;
    }
    let ExprNode::Send { recv: Some(rej_recv), method: rej_m, args: rej_args, block: Some(rej_blk), .. } =
        &*uniq_recv.node
    else {
        return false;
    };
    if rej_m.as_str() != "reject" || !rej_args.is_empty() {
        return false;
    }
    let ExprNode::Lambda { params: rparams, body: rbody, .. } = &*rej_blk.node else { return false };
    let [rp] = rparams.as_slice() else { return false };
    if !is_blank_call(rbody, rp.as_str()) {
        return false;
    }
    let ExprNode::Send { recv: Some(map_recv), method: map_m, args: map_args, block: Some(map_blk), .. } =
        &*rej_recv.node
    else {
        return false;
    };
    if map_m.as_str() != "map" || !map_args.is_empty() {
        return false;
    }
    let ExprNode::Lambda { params: mparams, body: mbody, .. } = &*map_blk.node else { return false };
    let [mp] = mparams.as_slice() else { return false };
    let is_norm = is_strip_downcase_expr(mbody, mp.as_str())
        || matches!(
            &*mbody.node,
            ExprNode::Send { recv: None, method, args, block: None, .. }
                if norm_methods.contains(method.as_str())
                    && args.len() == 1
                    && matches!(&*args[0].node, ExprNode::Var { name, .. } if name == mp)
        );
    if !is_norm {
        return false;
    }
    let ExprNode::Send { recv: Some(split_recv), method: split_m, args: split_args, block: None, .. } =
        &*map_recv.node
    else {
        return false;
    };
    if split_m.as_str() != "split" || split_args.len() != 1 {
        return false;
    }
    let ExprNode::Lit { value: Literal::Str { value: sep } } = &*split_args[0].node else {
        return false;
    };
    if sep.len() != 1 || !sep.is_ascii() {
        return false;
    }
    let span = e.span;
    let src = split_recv.clone();
    let sep_lit = Expr::new(span, ExprNode::Lit { value: Literal::Str { value: sep.clone() } });
    *e = make_active_support_call(span, "_rh_split_normalized_uniq", vec![src, sep_lit]);
    true
}

fn try_prefilter_const_regex_scan(
    e: &mut Expr,
    regex_consts: &HashMap<String, RegexPrefilter>,
    inside_prefiltered_block: bool,
) -> bool {
    if regex_consts.is_empty() {
        return false;
    }
    // Form A: `<str>.to_enum(:scan, CONST).map { Regexp.last_match[0] }`
    if let ExprNode::Send { recv: Some(map_recv), method: map_m, args: map_args, block: Some(map_blk), .. } =
        &*e.node
        && map_m.as_str() == "map"
        && map_args.is_empty()
        && let ExprNode::Lambda { params, body, .. } = &*map_blk.node
        && params.is_empty()
        && is_last_match_zero(body)
        && let ExprNode::Send { recv: Some(src), method: te_m, args: te_args, block: None, .. } = &*map_recv.node
        && te_m.as_str() == "to_enum"
        && te_args.len() == 2
        && matches!(&*te_args[0].node, ExprNode::Lit { value: Literal::Sym { value } } if value.as_str() == "scan")
        && let Some(pf) = lookup_regex_const(&te_args[1], regex_consts)
    {
        let span = e.span;
        let src_expr = src.clone();
        let re_expr = te_args[1].clone();
        *e = make_prefiltered_scan_call(span, src_expr, re_expr, pf, true);
        return true;
    }

    // Form B: `<str>.scan(CONST)` (when not already inside a block that has `include?` prefilter)
    if !inside_prefiltered_block
        && let ExprNode::Send { recv: Some(src), method: scan_m, args: scan_args, block: None, .. } = &*e.node
        && scan_m.as_str() == "scan"
        && scan_args.len() == 1
        && let Some(pf) = lookup_regex_const(&scan_args[0], regex_consts)
    {
        let span = e.span;
        let src_expr = src.clone();
        let re_expr = scan_args[0].clone();
        *e = make_prefiltered_scan_call(span, src_expr, re_expr, pf, false);
        return true;
    }

    false
}

fn is_last_match_zero(e: &Expr) -> bool {
    let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*e.node else {
        return false;
    };
    if method.as_str() != "[]"
        || args.len() != 1
        || !matches!(&*args[0].node, ExprNode::Lit { value: Literal::Int { value: 0 } })
    {
        return false;
    }
    matches!(
        &*r.node,
        ExprNode::Send { recv: Some(rr), method: rm, args: ra, block: None, .. }
            if rm.as_str() == "last_match"
                && ra.is_empty()
                && matches!(&*rr.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "Regexp"))
    )
}

fn lookup_regex_const<'a>(
    arg: &Expr,
    regex_consts: &'a HashMap<String, RegexPrefilter>,
) -> Option<&'a RegexPrefilter> {
    let ExprNode::Const { path } = &*arg.node else { return None };
    let joined = path.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("::");
    regex_consts.get(&joined)
}

fn make_prefiltered_scan_call(
    span: Span,
    src: Expr,
    re: Expr,
    pf: &RegexPrefilter,
    full_match: bool,
) -> Expr {
    let exact_arg = match &pf.exact {
        Some(s) => Expr::new(span, ExprNode::Lit { value: Literal::Str { value: s.clone() } }),
        None => Expr::new(span, ExprNode::Lit { value: Literal::Nil }),
    };
    let ci_arg = match &pf.ci_pattern {
        Some(pat) => Expr::new(
            span,
            ExprNode::Lit { value: Literal::Regex { pattern: pat.clone(), flags: "i".to_string() } },
        ),
        None => Expr::new(span, ExprNode::Lit { value: Literal::Nil }),
    };
    make_active_support_call(
        span,
        "_rh_scan_prefiltered",
        vec![
            src,
            re,
            exact_arg,
            ci_arg,
            Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: full_match } }),
        ],
    )
}

/// Guard `<var>.sub(/\A<char>+<rest>/, rep)` with a single `getbyte(0) == <byte>`
/// check when the receiver is a plain local variable and the regex is anchored at
/// `\A` with a required ASCII literal first byte (e.g., `/\A#+\s*/` in `Card.first_line_of`).
fn try_guard_anchored_sub(e: &mut Expr) -> bool {
    let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*e.node else {
        return false;
    };
    if method.as_str() != "sub" || args.len() != 2 {
        return false;
    }
    let ExprNode::Var { .. } = &*r.node else { return false };
    let ExprNode::Lit { value: Literal::Regex { pattern, flags } } = &*args[0].node else {
        return false;
    };
    // Only guard when the replacement argument is a pure String literal so any
    // side-effectful or raising replacement expression is always evaluated.
    if !matches!(&*args[1].node, ExprNode::Lit { value: Literal::Str { .. } }) {
        return false;
    }
    if flags.contains('i') || flags.contains('x') || !pattern.starts_with("\\A") || pattern.contains('|') {
        return false;
    }
    let rest = &pattern.as_bytes()[2..];
    if rest.is_empty() {
        return false;
    }
    let first_byte = rest[0];
    // Require plain non-meta ASCII byte NOT made optional by `?` or `*`.
    if !first_byte.is_ascii()
        || matches!(first_byte, b'\\' | b'.' | b'^' | b'$' | b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'?' | b'*' | b'+')
    {
        return false;
    }
    if rest.len() >= 2 && matches!(rest[1], b'?' | b'*') {
        return false;
    }
    if rest.len() >= 3 && rest[1] == b'{' && rest[2] == b'0' {
        return false;
    }
    let span = e.span;
    let var_expr = r.clone();
    let orig = e.clone();
    // `(v.is_a?(::String) && v.getbyte(0) != <byte>) ? v.dup : v.sub(...)`
    let is_str = Expr::new(
        span,
        ExprNode::Send {
            recv: Some(var_expr.clone()),
            method: Symbol::from("is_a?"),
            args: vec![Expr::new(span, ExprNode::Const { path: vec![Symbol::from("String")] })],
            block: None,
            parenthesized: true,
        },
    );
    let getbyte = Expr::new(
        span,
        ExprNode::Send {
            recv: Some(var_expr.clone()),
            method: Symbol::from("getbyte"),
            args: vec![Expr::new(span, ExprNode::Lit { value: Literal::Int { value: 0 } })],
            block: None,
            parenthesized: true,
        },
    );
    let neq = Expr::new(
        span,
        ExprNode::Send {
            recv: Some(getbyte),
            method: Symbol::from("!="),
            args: vec![Expr::new(span, ExprNode::Lit { value: Literal::Int { value: first_byte as i64 } })],
            block: None,
            parenthesized: false,
        },
    );
    let cond = Expr::new(
        span,
        ExprNode::BoolOp {
            op: BoolOpKind::And,
            surface: crate::expr::BoolOpSurface::Symbol,
            left: is_str,
            right: neq,
        },
    );
    let dup_call = Expr::new(
        span,
        ExprNode::Send {
            recv: Some(var_expr),
            method: Symbol::from("dup"),
            args: vec![],
            block: None,
            parenthesized: false,
        },
    );
    *e = Expr::new(span, ExprNode::If { cond, then_branch: dup_call, else_branch: orig });
    true
}

fn expr_model_dt_col<'a>(
    recv: &Option<Expr>,
    col_name: &Symbol,
    model_dt_cols: &'a HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&'a HashSet<Symbol>>,
) -> bool {
    match recv {
        None => own_dt_cols.is_some_and(|cols| cols.contains(col_name)),
        Some(r) => {
            if matches!(&*r.node, ExprNode::SelfRef) {
                return own_dt_cols.is_some_and(|cols| cols.contains(col_name));
            }
            if let Some(Ty::Class { id, .. }) = &r.ty {
                return model_dt_cols.get(id).is_some_and(|cols| cols.contains(col_name));
            }
            false
        }
    }
}

fn rewrite_json_render_hash_timestamps(
    e: &mut Expr,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&HashSet<Symbol>>,
) {
    let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &mut *e.node else {
        return;
    };
    let is_json_render = matches!(method.as_str(), "encode" | "encode_escaped")
        && matches!(
            &*r.node,
            ExprNode::Const { path }
                if path.len() >= 2
                    && path[path.len() - 2].as_str() == "ActionController"
                    && path[path.len() - 1].as_str() == "JsonRender"
        );
    if !is_json_render || args.is_empty() {
        return;
    }
    rewrite_hash_dt_leaves(&mut args[0], model_dt_cols, own_dt_cols);
}

fn rewrite_hash_dt_leaves(
    e: &mut Expr,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&HashSet<Symbol>>,
) {
    match &mut *e.node {
        ExprNode::Hash { entries, .. } => {
            for (_, v) in entries.iter_mut() {
                rewrite_hash_dt_leaves(v, model_dt_cols, own_dt_cols);
            }
        }
        ExprNode::Array { elements, .. } => {
            for el in elements.iter_mut() {
                rewrite_hash_dt_leaves(el, model_dt_cols, own_dt_cols);
            }
        }
        ExprNode::Send { recv, method, args, block: None, .. }
            if args.is_empty() && expr_model_dt_col(recv, method, model_dt_cols, own_dt_cols) =>
        {
            *method = Symbol::from(format!("_rh_json_{}", method.as_str()));
        }
        _ => {}
    }
}

/// Extract `(model_recv_opt, dt_col, utc)` from `<rec>.<dt_col>` or `<rec>.<dt_col>.utc`.
fn match_dt_col_chain(
    expr: &Expr,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&HashSet<Symbol>>,
) -> Option<(Option<Expr>, Symbol, bool)> {
    let ExprNode::Send { recv, method, args, block: None, .. } = &*expr.node else {
        return None;
    };
    if !args.is_empty() {
        return None;
    }
    if method.as_str() == "utc" {
        let inner = recv.as_ref()?;
        let ExprNode::Send { recv: ir, method: im, args: ia, block: None, .. } = &*inner.node else {
            return None;
        };
        if ia.is_empty() && expr_model_dt_col(ir, im, model_dt_cols, own_dt_cols) {
            return Some((ir.clone(), im.clone(), true));
        }
        return None;
    }
    if expr_model_dt_col(recv, method, model_dt_cols, own_dt_cols) {
        return Some((recv.clone(), method.clone(), false));
    }
    None
}

fn try_lower_db_time_iso8601(
    e: &mut Expr,
    model_dt_cols: &HashMap<ClassId, HashSet<Symbol>>,
    own_dt_cols: Option<&HashSet<Symbol>>,
) {
    // Pattern 1: direct `<rec>.<dt_col>[.utc].iso8601([digits])`
    if let ExprNode::Send { recv: Some(r), method, args, block: None, .. } = &*e.node
        && method.as_str() == "iso8601"
        && args.len() <= 1
        && let Some((model_recv, col, utc)) = match_dt_col_chain(r, model_dt_cols, own_dt_cols)
    {
        let span = e.span;
        let digits = args
            .first()
            .cloned()
            .unwrap_or_else(|| Expr::new(span, ExprNode::Lit { value: Literal::Int { value: 0 } }));
        let call = Expr::new(
            span,
            ExprNode::Send {
                recv: model_recv,
                method: Symbol::from(format!("_rh_iso8601_{}", col.as_str())),
                args: vec![
                    digits,
                    Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: utc } }),
                ],
                block: None,
                parenthesized: true,
            },
        );
        // Preserve `NoMethodError` if the nullable column happens to be NULL.
        let nil_err = Expr::new(
            span,
            ExprNode::Send {
                recv: Some(Expr::new(span, ExprNode::Lit { value: Literal::Nil })),
                method: Symbol::from("iso8601"),
                args: vec![],
                block: None,
                parenthesized: false,
            },
        );
        *e = Expr::new(
            span,
            ExprNode::BoolOp {
                op: BoolOpKind::Or,
                surface: crate::expr::BoolOpSurface::Symbol,
                left: call,
                right: nil_err,
            },
        );
        return;
    }

    // Pattern 2: safe-nav `(__safe_nav* = <rec>.<dt_col>[.utc]) && __safe_nav*.iso8601([digits])`
    // and double safe-nav `(__safe_nav1 = <rec>.<dt_col>) && (__safe_nav2 = __safe_nav1.utc) && __safe_nav2.iso8601([digits])`.
    // Restrict to compiler-generated `__safe_nav*` temporaries so source-written
    // local assignments (`(ts = rec.created_at) && ts.iso8601`) keep binding `ts`.
    if let ExprNode::BoolOp { op: BoolOpKind::And, left, right, .. } = &*e.node
        && let ExprNode::Assign { target: LValue::Var { name: sn_var, .. }, value: assigned } = &*left.node
        && sn_var.as_str().starts_with("__safe_nav")
    {
        // Single safe-nav: `(__sn = <rec>.<dt_col>[.utc]) && __sn.iso8601([d])`
        if let ExprNode::Send { recv: Some(rr), method: rm, args: rargs, block: None, .. } = &*right.node
            && rm.as_str() == "iso8601"
            && rargs.len() <= 1
            && rargs.first().is_none_or(|a| matches!(&*a.node, ExprNode::Lit { .. }))
            && matches!(&*rr.node, ExprNode::Var { name, .. } if name == sn_var)
            && let Some((model_recv, col, utc)) = match_dt_col_chain(assigned, model_dt_cols, own_dt_cols)
        {
            let span = e.span;
            let digits = rargs
                .first()
                .cloned()
                .unwrap_or_else(|| Expr::new(span, ExprNode::Lit { value: Literal::Int { value: 0 } }));
            *e = Expr::new(
                span,
                ExprNode::Send {
                    recv: model_recv,
                    method: Symbol::from(format!("_rh_iso8601_{}", col.as_str())),
                    args: vec![
                        digits,
                        Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: utc } }),
                    ],
                    block: None,
                    parenthesized: true,
                },
            );
            return;
        }
        // Double safe-nav (right-associated):
        // `(__safe_nav1 = <rec>.<dt_col>) && ((__safe_nav2 = __safe_nav1.utc) && __safe_nav2.iso8601([d]))`
        if let ExprNode::BoolOp { op: BoolOpKind::And, left: l2, right: r2, .. } = &*right.node
            && let ExprNode::Assign { target: LValue::Var { name: s2_var, .. }, value: v2 } = &*l2.node
            && s2_var.as_str().starts_with("__safe_nav")
            && let ExprNode::Send { recv: Some(u_recv), method: u_m, args: u_args, block: None, .. } = &*v2.node
            && u_m.as_str() == "utc"
            && u_args.is_empty()
            && matches!(&*u_recv.node, ExprNode::Var { name, .. } if name == sn_var)
            && let ExprNode::Send { recv: Some(i_recv), method: i_m, args: i_args, block: None, .. } = &*r2.node
            && i_m.as_str() == "iso8601"
            && i_args.len() <= 1
            && i_args.first().is_none_or(|a| matches!(&*a.node, ExprNode::Lit { .. }))
            && matches!(&*i_recv.node, ExprNode::Var { name, .. } if name == s2_var)
            && let Some((model_recv, col, false)) = match_dt_col_chain(assigned, model_dt_cols, own_dt_cols)
        {
            let span = e.span;
            let digits = i_args
                .first()
                .cloned()
                .unwrap_or_else(|| Expr::new(span, ExprNode::Lit { value: Literal::Int { value: 0 } }));
            *e = Expr::new(
                span,
                ExprNode::Send {
                    recv: model_recv,
                    method: Symbol::from(format!("_rh_iso8601_{}", col.as_str())),
                    args: vec![
                        digits,
                        Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: true } }),
                    ],
                    block: None,
                    parenthesized: true,
                },
            );
            return;
        }
    }

    // Left-associated double safe-nav:
    // `((__s1 = <rec>.<dt_col>) && (__s2 = __s1.utc)) && __s2.iso8601([d])`
    if let ExprNode::BoolOp { op: BoolOpKind::And, left, right, .. } = &*e.node
        && let ExprNode::BoolOp { op: BoolOpKind::And, left: l1, right: r1, .. } = &*left.node
        && let ExprNode::Assign { target: LValue::Var { name: s1_var, .. }, value: v1 } = &*l1.node
        && let ExprNode::Assign { target: LValue::Var { name: s2_var, .. }, value: v2 } = &*r1.node
        && let ExprNode::Send { recv: Some(u_recv), method: u_m, args: u_args, block: None, .. } = &*v2.node
        && u_m.as_str() == "utc"
        && u_args.is_empty()
        && matches!(&*u_recv.node, ExprNode::Var { name, .. } if name == s1_var)
        && let ExprNode::Send { recv: Some(i_recv), method: i_m, args: i_args, block: None, .. } = &*right.node
        && i_m.as_str() == "iso8601"
        && i_args.len() <= 1
        && i_args.first().is_none_or(|a| matches!(&*a.node, ExprNode::Lit { .. }))
        && matches!(&*i_recv.node, ExprNode::Var { name, .. } if name == s2_var)
        && let Some((model_recv, col, false)) = match_dt_col_chain(v1, model_dt_cols, own_dt_cols)
    {
        let span = e.span;
        let digits = i_args
            .first()
            .cloned()
            .unwrap_or_else(|| Expr::new(span, ExprNode::Lit { value: Literal::Int { value: 0 } }));
        *e = Expr::new(
            span,
            ExprNode::Send {
                recv: model_recv,
                method: Symbol::from(format!("_rh_iso8601_{}", col.as_str())),
                args: vec![
                    digits,
                    Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: true } }),
                ],
                block: None,
                parenthesized: true,
            },
        );
    }
}

/// Collect field reader names and constant names of any `Data.define(:a, :b, ...)`
/// constants declared directly on `lc` so pure-method analysis recognizes read-only
/// accesses and `.new` construction on locally defined Data structs generically.
fn collect_local_data_info(lc: &LibraryClass) -> (HashSet<String>, HashSet<String>) {
    let mut fields = HashSet::default();
    let mut consts = HashSet::default();
    for (cname, val) in &lc.constants {
        let mut cur = unwrap_freeze(val);
        if let ExprNode::Send { recv: Some(r), method, args, .. } = &*cur.node
            && method.as_str() == "define"
            && matches!(&*r.node, ExprNode::Const { path } if path.last().is_some_and(|s| s.as_str() == "Data"))
        {
            consts.insert(cname.as_str().to_string());
            for arg in args {
                if let ExprNode::Lit { value: Literal::Sym { value } } = &*arg.node {
                    fields.insert(value.as_str().to_string());
                }
            }
        }
        let _ = &mut cur;
    }
    (fields, consts)
}

/// Auto-memoize provably pure class methods on non-AR utility classes that
/// perform regex scanning (`scan` / `to_enum(:scan)` / `_rh_scan_prefiltered`)
/// over `*args` (or 1-2 string args) in `Fiber[:__rh_pure_memo]` (cleared at
/// the end of every request in `Main.dispatch_core`).
fn memoize_pure_scan_class_methods(lc: &mut LibraryClass) {
    let class_name = lc.name.0.as_str().to_string();
    let (data_fields, data_consts) = collect_local_data_info(lc);
    let mut pure_names: HashSet<String> = HashSet::default();
    let mut changed = true;
    while changed {
        changed = false;
        for m in &lc.methods {
            if m.receiver != MethodReceiver::Class || pure_names.contains(m.name.as_str()) {
                continue;
            }
            if is_memoizable_pure_class_method(m, &class_name, &pure_names, &data_fields, &data_consts) {
                pure_names.insert(m.name.as_str().to_string());
                changed = true;
            }
        }
    }
    if pure_names.is_empty() {
        return;
    }

    for m in &mut lc.methods {
        if m.receiver != MethodReceiver::Class || !pure_names.contains(m.name.as_str()) {
            continue;
        }
        if !body_contains_scan_or_pure_call(&m.body, &pure_names) {
            continue;
        }
        if expr_contains_return(&m.body) {
            continue;
        }
        let args_array_src = if m.params.len() == 1 && m.params[0].rest && !m.params[0].keyword {
            m.params[0].name.as_str().to_string()
        } else if m.params.len() == 1
            && !m.params[0].rest
            && !m.params[0].keyword
            && !m.params[0].forwarding
            && m.params[0].default.is_none()
        {
            m.params[0].name.as_str().to_string()
        } else if !m.params.is_empty()
            && m.params.len() <= 2
            && m.params.iter().all(|p| !p.rest && !p.keyword && !p.forwarding && p.default.is_none())
        {
            let elems = m.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
            format!("[{elems}]")
        } else {
            continue;
        };

        let tag_sym = super::expr::ruby_str_literal(&format!("{class_name}.{}", m.name.as_str()));
        let prelude_src = format!(
            "def self.__rh_p\n\
               __rh_pm = ::Fiber[:__rh_pure_memo]\n\
               if __rh_pm\n\
                 __rh_hit = ::ActiveSupport._rh_pure_memo_get(__rh_pm, :{tag_sym}, {args_array_src})\n\
                 return __rh_hit unless __rh_hit.equal?(::ActiveSupport::RH_PURE_MEMO_MISS)\n\
               end\n\
             end\n"
        );
        let epilogue_src = format!(
            "def self.__rh_e\n\
               __rh_res = RH_PURE_MEMO_BODY_PLACEHOLDER\n\
               ::ActiveSupport._rh_pure_memo_put(__rh_pm, :{tag_sym}, {args_array_src}, __rh_res) if __rh_pm\n\
               __rh_res\n\
             end\n"
        );
        let prelude = crate::runtime_src::parse_methods(&prelude_src)
            .expect("cruby_peepholes: pure memo prelude parses")
            .remove(0)
            .body;
        let mut epilogue = crate::runtime_src::parse_methods(&epilogue_src)
            .expect("cruby_peepholes: pure memo epilogue parses")
            .remove(0)
            .body;

        let orig_body = std::mem::replace(
            &mut m.body,
            Expr::new(Span::synthetic(), ExprNode::Lit { value: Literal::Nil }),
        );
        let (prefix_stmts, tail_expr) = match *orig_body.node {
            ExprNode::Seq { mut exprs } if !exprs.is_empty() => {
                let last = exprs.pop().unwrap();
                (exprs, last)
            }
            _ => (Vec::new(), orig_body),
        };
        replace_placeholder_const(&mut epilogue, "RH_PURE_MEMO_BODY_PLACEHOLDER", &tail_expr);

        let mut all_stmts = Vec::new();
        match *prelude.node {
            ExprNode::Seq { exprs } => all_stmts.extend(exprs),
            _ => all_stmts.push(prelude),
        }
        all_stmts.extend(prefix_stmts);
        match *epilogue.node {
            ExprNode::Seq { exprs } => all_stmts.extend(exprs),
            _ => all_stmts.push(epilogue),
        }
        m.body = Expr::new(Span::synthetic(), ExprNode::Seq { exprs: all_stmts });
    }
}

fn replace_placeholder_const(e: &mut Expr, placeholder: &str, replacement: &Expr) {
    if matches!(&*e.node, ExprNode::Const { path } if path.len() == 1 && path[0].as_str() == placeholder) {
        *e = replacement.clone();
        return;
    }
    e.node.for_each_child_mut(&mut |c| replace_placeholder_const(c, placeholder, replacement));
}

fn expr_contains_return(e: &Expr) -> bool {
    if matches!(&*e.node, ExprNode::Return { .. }) {
        return true;
    }
    let mut found = false;
    e.node.for_each_child(&mut |c| found |= expr_contains_return(c));
    found
}

fn body_contains_scan_or_pure_call(e: &Expr, pure_names: &HashSet<String>) -> bool {
    if let ExprNode::Send { method, .. } = &*e.node {
        let m = method.as_str();
        if m == "scan" || m == "_rh_scan_prefiltered" || m == "to_enum" || pure_names.contains(m) {
            return true;
        }
    }
    let mut found = false;
    e.node.for_each_child(&mut |c| found |= body_contains_scan_or_pure_call(c, pure_names));
    found
}

const PURE_METHODS: &[&str] = &[
    "compact", "flat_map", "filter_map", "map", "select", "reject", "uniq", "flatten",
    "to_s", "to_i", "to_f", "to_a", "to_h", "to_sym", "downcase", "upcase", "strip",
    "lstrip", "rstrip", "chomp", "chop", "squeeze", "tr", "sub", "gsub", "split",
    "slice", "byteslice", "include?", "start_with?", "end_with?", "empty?", "nil?",
    "match", "match?", "scan", "to_enum", "last_match", "[]", "first", "last",
    "length", "size", "count", "any?", "all?", "none?", "group_by", "values",
    "values_at", "keys", "merge", "max", "min", "sort", "sort_by", "reverse",
    "join", "zip", "each", "each_with_object", "new", "present?", "blank?", "freeze",
    "==", "!=", "<", ">", "<=", ">=", "+", "-", "*", "/", "%", "!",
    "_rh_scan_prefiltered", "_rh_first_present_line", "_rh_split_normalized_uniq",
];

fn is_memoizable_pure_class_method(
    m: &MethodDef,
    class_name: &str,
    pure_names: &HashSet<String>,
    data_fields: &HashSet<String>,
    data_consts: &HashSet<String>,
) -> bool {
    if m.block_param.is_some() || m.has_anonymous_block || m.unsupported_formals.is_some() {
        return false;
    }
    let ok_params = (m.params.len() == 1 && m.params[0].rest && !m.params[0].keyword)
        || (!m.params.is_empty()
            && m.params.len() <= 2
            && m.params.iter().all(|p| !p.rest && !p.keyword && !p.forwarding && p.default.is_none()));
    if !ok_params {
        return false;
    }
    expr_is_pure(&m.body, class_name, pure_names, data_fields, data_consts)
}

fn expr_is_pure(
    e: &Expr,
    class_name: &str,
    pure_names: &HashSet<String>,
    data_fields: &HashSet<String>,
    data_consts: &HashSet<String>,
) -> bool {
    match &*e.node {
        ExprNode::Ivar { .. }
        | ExprNode::Super { .. }
        | ExprNode::Yield { .. }
        | ExprNode::Raise { .. }
        | ExprNode::BeginRescue { .. } => return false,
        ExprNode::Var { name, .. } if name.as_str().starts_with('$') || name.as_str().starts_with("@@") => {
            return false;
        }
        ExprNode::Assign { target, .. } | ExprNode::OpAssign { target, .. } => {
            if !matches!(target, LValue::Var { .. }) {
                return false;
            }
        }
        ExprNode::Const { path } => {
            let head = path.first().map(|s| s.as_str()).unwrap_or("");
            if matches!(head, "Db" | "ActiveRecord" | "Time" | "Date" | "ENV" | "File" | "IO" | "Dir" | "Random" | "SecureRandom" | "Current" | "Rails" | "Kernel" | "Object") {
                return false;
            }
        }
        ExprNode::Send { recv, method, .. } => {
            let m = method.as_str();
            let pure_ctor = m == "new"
                && matches!(
                    recv,
                    Some(r) if matches!(
                        &*r.node,
                        ExprNode::Const { path } if path.last().is_some_and(|s| {
                            let name = s.as_str();
                            data_consts.contains(name)
                                || matches!(name, "Set" | "String" | "Array" | "Hash" | "Regexp")
                        })
                    )
                );
            let allowed = (m != "new" && PURE_METHODS.contains(&m))
                || pure_ctor
                || data_fields.contains(m)
                || (recv.is_none() && pure_names.contains(m))
                || matches!(
                    recv,
                    Some(r) if matches!(&*r.node, ExprNode::Const { path } if path.first().is_some_and(|s| s.as_str() == class_name))
                        && pure_names.contains(m)
                );
            if !allowed {
                return false;
            }
        }
        _ => {}
    }
    let mut ok = true;
    e.node.for_each_child(&mut |c| {
        if ok && !expr_is_pure(c, class_name, pure_names, data_fields, data_consts) {
            ok = false;
        }
    });
    ok
}

fn make_active_support_call(span: Span, method: &str, args: Vec<Expr>) -> Expr {
    Expr::new(
        span,
        ExprNode::Send {
            recv: Some(Expr::new(
                span,
                ExprNode::Const { path: vec![Symbol::from("ActiveSupport")] },
            )),
            method: Symbol::from(method),
            args,
            block: None,
            parenthesized: true,
        },
    )
}
