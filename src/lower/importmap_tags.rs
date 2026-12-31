//! importmap-rails' tag helpers, where they ask for more than every pin preloaded: each brought to a call that is given the paths it
//! preloads. The import map is read at ingest, so which pins an entry point preloads is known here.

use crate::App;
use crate::app::{ImportmapPin, Preload};
use crate::diagnostic::Diagnostic;
use crate::expr::{ArrayStyle, Expr, ExprNode, InterpPart, Literal};
use crate::ident::Symbol;
use crate::span::Span;
use crate::ty::Ty;

/// What `view_to_library` writes as `ActionView::ViewHelpers.<name>`, the underscore dropped. No app can have a helper of the name.
pub(crate) const SETTLED: [&str; 7] = [
    "_importmap_tags",
    "_importmap_tags_for",
    "_importmap_json_tag",
    "_importmap_link_tags",
    "_importmap_link_tags_for",
    "_importmap_preload_tags",
    "_importmap_module_tag",
];

const HELPERS: [&str; 5] = [
    "javascript_importmap_tags",
    "javascript_inline_importmap_tag",
    "javascript_importmap_module_preload_tags",
    "javascript_import_module_tag",
    "javascript_module_preload_tag",
];

pub fn apply(app: &mut App) -> Vec<Diagnostic> {
    // An app's own helper of the name is the one its views call.
    let own_names: Vec<&str> = HELPERS
        .into_iter()
        .filter(|name| !app.library_classes.iter().any(|lc| lc.methods().any(|m| m.name.as_str() == *name)))
        .collect();
    let asset_host = super::asset_host::named(app);
    let App { views, importmap, engine_importmaps, .. } = app;
    let maps = Maps {
        own: importmap.as_ref().map(|m| m.pins.as_slice()),
        engines: engine_importmaps.iter().map(|(module, map)| (module.as_str(), map.pins.as_slice())).collect(),
        names: own_names,
        asset_host,
    };
    let mut diags = Vec::new();
    views.iter_mut().for_each(|v| maps.rewrite(&mut v.body, &mut diags));
    diags
}

struct Maps<'a> {
    own: Option<&'a [ImportmapPin]>,
    engines: Vec<(&'a str, &'a [ImportmapPin])>,
    names: Vec<&'a str>,
    asset_host: bool,
}

type Call = (&'static str, Vec<Expr>);

impl Maps<'_> {
    fn rewrite(&self, e: &mut Expr, diags: &mut Vec<Diagnostic>) {
        e.node.for_each_child_mut(&mut |c| self.rewrite(c, diags));
        let ExprNode::Send { recv: None, method, args, block: None, .. } = &*e.node else { return };
        if !self.names.contains(&method.as_str()) {
            return;
        }
        match self.settled(method.as_str(), args, e.span) {
            // The runtime puts the host on every path in the map's JSON, and Rails on none in JSON the page gives.
            Ok(Some(("_importmap_json_tag", _))) if self.asset_host && !args.is_empty() => {
                diags.push(Diagnostic::unsupported(e.span, None, method.as_str(), "an import map given as JSON, where the app has an asset host".to_string()));
            }
            Ok(Some((name, args))) => {
                *e.node = ExprNode::Send { recv: None, method: Symbol::from(name), args, block: None, parenthesized: true };
            }
            Ok(None) => {}
            Err(why) => diags.push(Diagnostic::unsupported(e.span, None, method.as_str(), why.to_string())),
        }
    }

    /// The call it comes to, or `None` for one `view_to_library` writes itself.
    fn settled(&self, method: &str, args: &[Expr], span: Span) -> Result<Option<Call>, &'static str> {
        let (positional, options) = match args.split_last() {
            Some((last, lead)) => match &*last.node {
                ExprNode::Hash { entries, .. } => (lead, entries.as_slice()),
                _ => (args, &[][..]),
            },
            None => (args, &[][..]),
        };
        let mut map = None;
        let mut entry = None;
        for (key, value) in options {
            match &*key.node {
                ExprNode::Lit { value: Literal::Sym { value: name } } if name.as_str() == "importmap" => map = Some(value),
                ExprNode::Lit { value: Literal::Sym { value: name } } if name.as_str() == "entry_point" => entry = Some(value.clone()),
                _ => return Err("only `importmap:` and `entry_point:` are options of the import map's tags"),
            }
        }
        const FORM: &str = "this form of an import map's tag is not supported";
        Ok(Some(match (method, positional) {
            ("javascript_importmap_tags", [] | [_]) if entry.is_none() => {
                let pins = match self.map(map) {
                    Ok(pins) => pins,
                    // With no import map of its own, the page keeps the stand-in the runtime writes.
                    Err(_) if map.is_none() => return Ok(None),
                    Err(why) => return Err(why),
                };
                if positional.iter().all(|e| literal(e).is_none_or(|n| !n.starts_with(':'))) && plain(pins) {
                    return Ok(None);
                }
                let entry = positional.first().cloned().unwrap_or_else(|| text("application", span));
                let json = text(&crate::ingest::app::importmap_json(pins), span);
                match preloads(pins, &entry)? {
                    Preloads::Known(links) => ("_importmap_tags", vec![json, links, imports(std::slice::from_ref(&entry), span)]),
                    Preloads::ByEntry(links, named) => ("_importmap_tags_for", vec![json, links, named, string(&entry)]),
                }
            }
            ("javascript_inline_importmap_tag", []) if options.is_empty() => {
                ("_importmap_json_tag", vec![text(&crate::ingest::app::importmap_json(self.map(None)?), span)])
            }
            ("javascript_inline_importmap_tag", [json]) if options.is_empty() => ("_importmap_json_tag", vec![string(json)]),
            ("javascript_importmap_module_preload_tags", [] | [_]) if map.is_none() => {
                match preloads(self.map(positional.first())?, &entry.unwrap_or_else(|| text("application", span)))? {
                    Preloads::Known(links) => ("_importmap_link_tags", vec![links]),
                    Preloads::ByEntry(links, named) => ("_importmap_link_tags_for", vec![links, named, string(&entry_of(options))]),
                }
            }
            ("javascript_import_module_tag", names) if options.is_empty() && names.iter().all(one_value) => {
                ("_importmap_module_tag", vec![imports(names, span)])
            }
            ("javascript_module_preload_tag", paths) if options.is_empty() && paths.iter().all(one_value) => {
                ("_importmap_preload_tags", vec![strings(paths.iter().map(string).collect(), span)])
            }
            _ => return Err(FORM),
        }))
    }

    /// The pins of `<Module>.importmap`, or of the app's own.
    fn map(&self, given: Option<&Expr>) -> Result<&[ImportmapPin], &'static str> {
        const UNREAD: &str = "the import map it is given is not one read at compile time";
        let own = self.own.ok_or("the app has no import map to write");
        let Some(given) = given else { return own };
        let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*given.node else { return Err(UNREAD) };
        if method.as_str() != "importmap" || !args.is_empty() {
            return Err(UNREAD);
        }
        match &*recv.node {
            ExprNode::Const { path } => {
                let module = path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::");
                self.engines.iter().find(|(name, _)| *name == module).map(|(_, pins)| *pins).ok_or(UNREAD)
            }
            ExprNode::Send { recv: Some(rails), method, .. }
                if method.as_str() == "application" && matches!(&*rails.node, ExprNode::Const { path } if path.last().is_some_and(|p| p.as_str() == "Rails")) =>
            {
                own
            }
            _ => Err(UNREAD),
        }
    }
}

/// Whether the runtime's own `javascript_importmap_tags` writes these as Rails does: each preloaded once, nothing to escape.
fn plain(pins: &[ImportmapPin]) -> bool {
    let odd = |s: &str| s.contains(['&', '<', '>', '"', '\'', '\\']);
    !pins.is_empty()
        && pins.iter().enumerate().all(|(i, p)| {
            p.preload == Preload::Always && p.integrity.is_none() && !odd(&p.name) && !odd(&p.path) && !pins[..i].iter().any(|before| before.path == p.path)
        })
}

enum Preloads {
    Known(Expr),
    /// Every link, and a line `<entry point> <link>` for each it is preloaded for (`*` for all).
    ByEntry(Expr, Expr),
}

fn preloads(pins: &[ImportmapPin], entry: &Expr) -> Result<Preloads, &'static str> {
    let span = entry.span;
    // By path, as the gem's Hash: one link for two names of one file, in the first one's place and with the last one's integrity.
    let known = |entries: &[&str]| {
        let mut kept: Vec<&ImportmapPin> = Vec::new();
        for pin in pins.iter().filter(|p| p.preloads(entries)) {
            match kept.iter_mut().find(|k| k.path == pin.path) {
                Some(held) => *held = pin,
                None => kept.push(pin),
            }
        }
        Preloads::Known(strings(kept.into_iter().map(|p| text(&link(p), span)).collect(), span))
    };
    if let Some(name) = literal(entry) {
        return Ok(known(&[&name]));
    }
    if let ExprNode::Array { elements, .. } = &*entry.node
        && let Some(names) = elements.iter().map(literal).collect::<Option<Vec<_>>>()
    {
        return Ok(known(&names.iter().map(String::as_str).collect::<Vec<_>>()));
    }
    if !pins.iter().any(|p| matches!(p.preload, Preload::For(_))) {
        return Ok(known(&[]));
    }
    if !one_value(entry) || matches!(entry.ty, Some(Ty::Sym)) {
        return Err("a pin names the entry points it preloads for, and this entry point is not known to be one String");
    }
    let all = "*".to_string();
    let mut links: Vec<String> = Vec::new();
    let mut named = String::from("\n");
    for pin in pins {
        let names = match &pin.preload {
            Preload::Always => std::slice::from_ref(&all),
            Preload::For(names) if !names.is_empty() => names.as_slice(),
            _ => continue,
        };
        if pins.iter().any(|other| other.path == pin.path && other.integrity != pin.integrity) {
            return Err("two pins of one file differ in `integrity:`, and the entry point is not written out");
        }
        let link = link(pin);
        names.iter().for_each(|name| named.push_str(&format!("{name} {link}\n")));
        if !links.contains(&link) {
            links.push(link);
        }
    }
    Ok(Preloads::ByEntry(strings(links.iter().map(|l| text(l, span)).collect(), span), text(&named, span)))
}

/// The rest of a pin's `<link rel="modulepreload" href="`, with a tab where the runtime puts the request's nonce.
fn link(pin: &ImportmapPin) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;");
    let integrity = pin.integrity.hash().map(|hash| format!(" integrity=\"{}\"", escape(hash))).unwrap_or_default();
    format!("{}\"\t{integrity}>", escape(&pin.path))
}

/// Not an Array, which `import "…"` and a path would write as its `inspect`.
fn one_value(e: &Expr) -> bool {
    !matches!(&*e.node, ExprNode::Array { .. } | ExprNode::Splat { .. } | ExprNode::Hash { .. }) && !matches!(e.ty, Some(Ty::Array { .. } | Ty::Hash { .. }))
}

fn entry_of(options: &[(Expr, Expr)]) -> Expr {
    options[0].1.clone()
}

/// `import "<name>"` for each, one to a line.
fn imports(names: &[Expr], span: Span) -> Expr {
    let mut parts = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let lead = if i == 0 { "import \"" } else { "\"\nimport \"" };
        parts.push(InterpPart::Text { value: lead.to_string() });
        parts.push(match literal(name) {
            Some(name) => InterpPart::Text { value: name.trim_start_matches(':').to_string() },
            None => InterpPart::Expr { expr: name.clone() },
        });
    }
    if !names.is_empty() {
        parts.push(InterpPart::Text { value: "\"".to_string() });
    }
    if parts.iter().all(|p| matches!(p, InterpPart::Text { .. })) {
        let whole: String = parts.iter().filter_map(|p| if let InterpPart::Text { value } = p { Some(value.as_str()) } else { None }).collect();
        return text(&whole, span);
    }
    let mut e = Expr::new(span, ExprNode::StringInterp { parts });
    e.ty = Some(Ty::Str);
    e
}

/// A literal's text, a Symbol's with its colon.
fn literal(e: &Expr) -> Option<String> {
    match &*e.node {
        ExprNode::Lit { value: Literal::Str { value } } => Some(value.to_string()),
        ExprNode::Lit { value: Literal::Sym { value } } => Some(format!(":{}", value.as_str())),
        _ => None,
    }
}

fn string(e: &Expr) -> Expr {
    if e.ty == Some(Ty::Str) || matches!(&*e.node, ExprNode::Lit { value: Literal::Str { .. } }) {
        return e.clone();
    }
    let mut s = Expr::new(e.span, ExprNode::Send { recv: Some(e.clone()), method: Symbol::from("to_s"), args: Vec::new(), block: None, parenthesized: false });
    s.ty = Some(Ty::Str);
    s
}

fn text(value: &str, span: Span) -> Expr {
    let mut e = Expr::new(span, ExprNode::Lit { value: Literal::Str { value: value.into() } });
    e.ty = Some(Ty::Str);
    e
}

fn strings(elements: Vec<Expr>, span: Span) -> Expr {
    let mut e = Expr::new(span, ExprNode::Array { elements, style: ArrayStyle::Brackets });
    e.ty = Some(Ty::Array { elem: std::sync::Arc::new(Ty::Str) });
    e
}
