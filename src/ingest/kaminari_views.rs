//! Kaminari's `paginate` helper, written out: the call renders the app's `kaminari/_paginator`, or the gem's own, and the
//! tags in it render the partials beside it, over `runtime/gems/kaminari`'s `Paginator`.
//!
//! ```erb
//! <%= paginate @loans, theme: "short" %>
//! <%= render partial: "kaminari/short/paginator", locals: { paginator: Kaminari::Helpers::Paginator.new(@loans.total_pages, …) } %>
//! ```
//!
//! The links to the pages beside it (`link_to_next_page`, `prev_page_url`), the `rel` tags and the caption are written the
//! same way:
//!
//! ```erb
//! <%= link_to_next_page @loans, "More" %>
//! <%= @loans.next_page ? link_to("More", Kaminari::Helpers.page_url(request.path, …), rel: "next") : nil %>
//! ```
//!
//! The links keep the request's own path, where Rails takes the first route of the action. Left as written, and so
//! reported: a call outside a template, a theme only known at run time, `views_prefix:`, `template:`, `paginator_class:`, a
//! `params:` that names another action, a route with the page or one of those `params:` in its path, a link's block, and
//! `page_entries_info` with no `entry_name:`, which only the model's class answers.
//!
//! The templates are kaminari-core 1.2.2's, under the licence beside them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::App;
use crate::controller_layout::controller_path;
use crate::diagnostic::DiagnosticKind;
use crate::dialect::View;
use crate::expr::{Expr, ExprNode, InterpPart, Literal};
use crate::ident::Symbol;
use crate::span::Span;
use crate::vfs::Vfs;

pub(super) const LOCALE: &str = include_str!("kaminari_views/kaminari.yml");

const TEMPLATES: &[(&str, &str)] = &[
    ("first_page", include_str!("kaminari_views/first_page.erb")),
    ("gap", include_str!("kaminari_views/gap.erb")),
    ("last_page", include_str!("kaminari_views/last_page.erb")),
    ("next_page", include_str!("kaminari_views/next_page.erb")),
    ("page", include_str!("kaminari_views/page.erb")),
    ("paginator", include_str!("kaminari_views/paginator.erb")),
    ("prev_page", include_str!("kaminari_views/prev_page.erb")),
];

/// What a tag's link goes to, of the paginator `p`; none for the gap.
const TAGS: &[(&str, Option<&str>)] = &[
    ("first_page", Some("1")),
    ("prev_page", Some("paginator.number - 1")),
    ("page", Some("page.number")),
    ("next_page", Some("paginator.number + 1")),
    ("last_page", Some("paginator.total_pages")),
    ("gap", None),
];

/// The gem's settings read from the initializers, by its own defaults.
struct Config {
    window: String,
    outer_window: String,
    left: String,
    right: String,
    param_name: String,
    /// Whether a name's plural is English's under `:en` and the name itself under another locale, as Rails has it for an app
    /// with no inflections of another locale, and no locale that falls back to `:en`.
    plural_by_locale: bool,
    /// What the routes name in their paths, where Rails would put the page or another param, with their controllers.
    in_paths: BTreeMap<String, BTreeSet<String>>,
    shown: ShownFrom,
    /// The folder of the template being read.
    folder: String,
}

struct Call {
    theme: Option<String>,
    options: BTreeMap<String, Expr>,
}

/// What the templates of a theme are handed beside the gem's own names, over all its calls.
#[derive(Default)]
struct Theme {
    extra: BTreeSet<String>,
    /// They ask which of them a call gave.
    asks: bool,
    asks_for_the_gems: bool,
}

pub(super) fn expand<V: Vfs + ?Sized>(app: &mut App, vfs: &V, dir: &Path) {
    let templated = |app: &App| {
        app.views
            .iter()
            .any(|v| !v.name.as_str().starts_with("kaminari/") && calls(&v.body))
    };
    if !crate::lower::kaminari::locked(app) {
        return;
    }
    let own = |name: &str| {
        let method = Symbol::from(name);
        app.helper_method_index.contains_key(&method) || app.view_visible_controller_methods.contains(&method) || app.library_classes
            .iter()
            .any(|lc| lc.is_module && lc.methods().any(|m| m.name.as_str() == name && m.receiver == crate::dialect::MethodReceiver::Instance))
    };
    // A route called `next_page` has a helper of the same name.
    let routed: BTreeSet<String> = crate::lower::routes::flatten_routes(app)
        .into_iter()
        .filter(|r| r.named)
        .flat_map(|r| [format!("{}_path", r.as_name), format!("{}_url", r.as_name)])
        .collect();
    let links: BTreeSet<&str> = LINKS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| app.views.iter().any(|v| names(&v.body, name)) && !own(name) && !routed.contains(*name))
        .collect();
    // Not one that asks a helper the app wrote its own of.
    let written: BTreeSet<&str> = links
        .iter()
        .copied()
        .filter(|name| {
            let asked: &[&str] = match *name {
                "link_to_next_page" => &["path_to_next_page"],
                "link_to_prev_page" | "link_to_previous_page" => &["path_to_prev_page"],
                "next_page_url" | "url_to_next_page" => &["next_page_path"],
                "prev_page_url" | "previous_page_url" | "url_to_prev_page" | "url_to_previous_page" => &["prev_page_path"],
                "rel_next_prev_link_tags" => &["path_to_next_page", "path_to_prev_page"],
                _ => &[],
            };
            !asked.iter().any(|name| own(name) || routed.contains(*name))
        })
        .collect();
    let paged = templated(app) && !own("paginate");
    if !paged && links.is_empty() {
        return;
    }
    let Some(mut config) = Config::read(vfs, dir) else {
        let detail = "Kaminari's settings are not literals the emitted app can take";
        for view in &mut app.views {
            if paged {
                decline(&mut view.body, detail);
            }
            decline_links(&mut view.body, &links, detail);
        }
        return;
    };
    config.shown = ShownFrom::of(app);
    for route in crate::lower::routes::flatten_routes(app) {
        for param in route.path_params {
            config.in_paths.entry(param).or_default().insert(route.controller.0.to_string());
        }
    }
    for view in &mut app.views {
        config.folder = folder_of(view);
        write_links(&mut view.body, &written, &config);
        decline_links(&mut view.body, &links, "its options, block or route give what the emitted app can't write the same");
    }
    if !paged {
        return;
    }
    // What the calls of one theme hand its templates beside the gem's own.
    let mut themes: BTreeMap<Option<String>, Theme> = BTreeMap::new();
    for view in &app.views {
        config.folder = folder_of(view);
        for_each_call(&view.body, &mut |e| {
            if let Some(call) = Call::read(e, &config) {
                let extra = call
                    .options
                    .keys()
                    .filter(|key| !OPTIONS.contains(&key.as_str()))
                    .cloned();
                themes.entry(call.theme).or_default().extra.extend(extra);
            }
        });
    }
    themes.retain(|theme, given| {
        let folder = folder(theme.as_deref());
        let mut wanted = vec!["paginator".to_string()];
        let mut seen = BTreeSet::new();
        while let Some(name) = wanted.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let file = format!("{folder}/_{name}");
            if !app.views.iter().any(|v| v.name.as_str() == file) {
                let template = TEMPLATES
                    .iter()
                    .find(|(own, _)| *own == name)
                    .filter(|_| theme.is_none());
                let beside = app
                    .views
                    .iter()
                    .find(|v| v.name.as_str().starts_with(&format!("{file}.")))
                    .and_then(|v| super::sources::path_of(v.body.span.file))
                    .and_then(|path| path.rsplit_once('/').map(|(folder, _)| folder.to_string()));
                let Some(view) =
                    template.and_then(|(_, source)| gem_template(&file, source, beside))
                else {
                    return false;
                };
                app.views.push(view);
            }
            // Not the one asked for alone: a locale's own (`_paginator.en`) may show other tags.
            if name == "paginator" {
                let localized = format!("{file}.");
                for view in app.views.iter().filter(|v| v.name.as_str() == file || v.name.as_str().starts_with(&localized)) {
                    let used = TAGS.iter().filter(|(tag, _)| names(&view.body, &format!("{tag}_tag")));
                    wanted.extend(used.map(|(tag, _)| tag.to_string()));
                }
            }
        }
        // `_first_page.en`, a locale's own, too.
        for view in app.views.iter_mut().filter(|v| {
            seen.iter().any(|name| {
                v.name
                    .as_str()
                    .strip_prefix(&format!("{folder}/_{name}"))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        }) {
            given.asks |= asks_what_is_given(&view.body);
            given.asks_for_the_gems |= asks_for_the_gems(&view.body);
            write_template(&mut view.body, &folder, &given.extra);
        }
        true
    });
    for view in &mut app.views {
        config.folder = folder_of(view);
        write_calls(&mut view.body, &themes, &config);
        decline(
            &mut view.body,
            "its theme, options or route give links the emitted app can't write the same",
        );
    }
}

fn folder_of(view: &View) -> String {
    let name = view.name.as_str();
    name.rsplit_once('/')
        .map_or("", |(folder, _)| folder)
        .to_string()
}

/// Which controllers may show a template: those of the folder it is under, the classes below them, and those of each
/// folder that names it.
#[derive(Default)]
struct ShownFrom {
    /// The controllers of each folder that has one.
    of: BTreeMap<String, BTreeSet<String>>,
    /// The folders whose controller or templates name one of a folder's.
    named_by: BTreeMap<String, BTreeSet<String>>,
    /// The folders named where no one controller's name is: a layout, a helper, a concern.
    named_anywhere: BTreeSet<String>,
    /// A render of a name only known at run time: it may be any template.
    any: bool,
}

impl ShownFrom {
    fn of(app: &App) -> ShownFrom {
        let mut shown = ShownFrom::default();
        let last = |name: &str| name.rsplit("::").next().unwrap_or(name).to_string();
        for controller in &app.controllers {
            let name = controller.name.0.as_str();
            let mut below = BTreeSet::from([name.to_string()]);
            // By the last name alone: `BaseController` in `module Admin` is written without it.
            while let Some(more) = app.controllers.iter().find(|c| {
                !below.contains(c.name.0.as_str())
                    && c.parent.as_ref().is_some_and(|parent| below.iter().any(|b| last(b) == last(parent.0.as_str())))
            }) {
                below.insert(more.name.0.to_string());
            }
            shown.of.entry(controller_path(name)).or_default().extend(below);
        }
        let models: BTreeSet<String> = app.models.iter().map(|m| crate::naming::snake_case(&last(m.name.0.as_str()))).collect();
        for controller in &app.controllers {
            let own = controller_path(controller.name.0.as_str());
            controller.actions().for_each(|action| shown.read(&action.body, Some(&own), &models));
        }
        for view in &app.views {
            let folder = folder_of(view);
            let own = shown.owner(&folder);
            shown.read(&view.body, own.as_deref(), &models);
            // `render @shelves` shows `shelves/_shelf` from anywhere, and what it renders.
            let one = crate::naming::singularize(folder.rsplit('/').next().unwrap_or(&folder));
            let file = view.name.as_str().rsplit('/').next().unwrap_or_default();
            if file.split('.').next() == Some(&format!("_{one}")) && (calls(&view.body) || names(&view.body, "render") || LINKS.iter().any(|(name, _)| names(&view.body, name))) {
                shown.named_anywhere.extend(own);
            }
        }
        let methods = app.library_classes.iter().flat_map(|lc| lc.methods()).chain(app.models.iter().flat_map(|m| m.methods()));
        methods.for_each(|m| shown.read(&m.body, None, &models));
        shown
    }

    /// The folder with a controller that `folder` is, or is under.
    fn owner(&self, folder: &str) -> Option<String> {
        let mut above = Some(folder.trim_start_matches('/'));
        while let Some(folder) = above {
            if self.of.contains_key(folder) {
                return Some(folder.to_string());
            }
            above = folder.rsplit_once('/').map(|(up, _)| up);
        }
        None
    }

    fn name(&mut self, text: &str, from: Option<&str>) {
        if let Some(owner) = text.rsplit_once('/').and_then(|(folder, _)| self.owner(folder)) {
            match from {
                Some(from) if from == owner => {}
                Some(from) => drop(self.named_by.entry(owner).or_default().insert(from.to_string())),
                None => drop(self.named_anywhere.insert(owner)),
            }
        }
    }

    fn read(&mut self, e: &Expr, from: Option<&str>, models: &BTreeSet<String>) {
        match &*e.node {
            ExprNode::Lit { value: Literal::Str { value } } => self.name(value, from),
            ExprNode::StringInterp { parts } => {
                if let Some(InterpPart::Text { value }) = parts.first() {
                    self.name(value, from);
                }
            }
            ExprNode::Send { method, args, .. } if matches!(method.as_str(), "render" | "render_to_string") => {
                for arg in args {
                    match &*arg.node {
                        ExprNode::Hash { entries, .. } => {
                            let template = |key: &Expr| matches!(literal(key).as_deref(), Some("partial" | "template" | "action" | "file" | "layout"));
                            self.any |= entries.iter().any(|(key, value)| template(key) && !told(value, models));
                        }
                        _ => self.any |= !told(arg, models),
                    }
                }
            }
            _ => {}
        }
        e.node.for_each_child(&mut |c| self.read(c, from, models));
    }

    /// Whether a controller `routed` names may show a template of `folder`, for all this can tell.
    fn may_be_by(&self, folder: &str, routed: &BTreeSet<String>) -> bool {
        let Some(owner) = self.owner(folder).filter(|_| !self.any) else { return true };
        let (mut seen, mut next) = (BTreeSet::new(), vec![&owner]);
        while let Some(folder) = next.pop() {
            if !seen.insert(folder) {
                continue;
            }
            if self.named_anywhere.contains(folder) || self.of[folder].iter().any(|c| routed.contains(c)) {
                return true;
            }
            next.extend(self.named_by.get(folder).into_iter().flatten());
        }
        false
    }
}

/// Whether what a `render` is handed says which template it shows: a name written out, or a record or list of them.
fn told(e: &Expr, models: &BTreeSet<String>) -> bool {
    let a_model = |name: &str| models.contains(name) || models.contains(&crate::naming::singularize(name));
    match &*e.node {
        ExprNode::Lit { .. } | ExprNode::Ivar { .. } => true,
        ExprNode::StringInterp { parts } => matches!(parts.first(), Some(InterpPart::Text { value }) if !value.is_empty()),
        ExprNode::If { then_branch, else_branch, .. } => told(then_branch, models) && told(else_branch, models),
        ExprNode::BoolOp { left, right, .. } => told(left, models) && told(right, models),
        ExprNode::Var { name, .. } => a_model(name.as_str()),
        ExprNode::Send { recv: None, method, args, .. } => args.is_empty() && a_model(method.as_str()),
        ExprNode::Send { method, .. } => method.as_str() == "new" || a_model(method.as_str()),
        _ => false,
    }
}

/// Told here: a template's call of a helper nothing defines is emitted as written.
fn decline(e: &mut Expr, detail: &str) {
    if is_call(e) {
        let detail = detail.to_string();
        e.diagnostic_mut()
            .get_or_insert(DiagnosticKind::Unsupported {
                target: None,
                construct: Symbol::from("paginate"),
                detail,
            });
        return;
    }
    e.node.for_each_child_mut(&mut |c| decline(c, detail));
}

fn decline_links(e: &mut Expr, links: &BTreeSet<&str>, detail: &str) {
    if let Some((name, _)) = link(e, links) {
        e.diagnostic_mut().get_or_insert(DiagnosticKind::Unsupported {
            target: None,
            construct: Symbol::from(name),
            detail: detail.to_string(),
        });
    }
    e.node.for_each_child_mut(&mut |c| decline_links(c, links, detail));
}

#[derive(Clone, Copy, PartialEq)]
enum Link {
    /// An anchor to the page before (`false`) or after (`true`).
    Anchor(bool),
    Path(bool),
    Url(bool),
    Rels,
    Caption,
}

const LINKS: &[(&str, Link)] = &[
    ("link_to_next_page", Link::Anchor(true)),
    ("link_to_prev_page", Link::Anchor(false)),
    ("link_to_previous_page", Link::Anchor(false)),
    ("next_page_path", Link::Path(true)),
    ("path_to_next_page", Link::Path(true)),
    ("prev_page_path", Link::Path(false)),
    ("previous_page_path", Link::Path(false)),
    ("path_to_prev_page", Link::Path(false)),
    ("path_to_previous_page", Link::Path(false)),
    ("next_page_url", Link::Url(true)),
    ("url_to_next_page", Link::Url(true)),
    ("prev_page_url", Link::Url(false)),
    ("previous_page_url", Link::Url(false)),
    ("url_to_prev_page", Link::Url(false)),
    ("url_to_previous_page", Link::Url(false)),
    ("rel_next_prev_link_tags", Link::Rels),
    ("page_entries_info", Link::Caption),
];

fn link(e: &Expr, links: &BTreeSet<&str>) -> Option<(&'static str, Link)> {
    let ExprNode::Send { recv: None, method, args, .. } = &*e.node else {
        return None;
    };
    LINKS.iter().find(|(name, _)| *name == method.as_str() && links.contains(name) && !args.is_empty()).copied()
}

fn write_links(e: &mut Expr, links: &BTreeSet<&str>, config: &Config) {
    e.node.for_each_child_mut(&mut |c| write_links(c, links, config));
    if let Some((_, kind)) = link(e, links)
        && let Some(written) = written_link(e, kind, config)
    {
        *e = written;
    }
}

fn written_link(e: &Expr, kind: Link, config: &Config) -> Option<Expr> {
    let ExprNode::Send { args, block: None, .. } = &*e.node else {
        return None;
    };
    let (text, options) = match (kind, args.as_slice()) {
        (Link::Anchor(_), [_, text, options @ ..]) => (Some(text), options),
        (Link::Anchor(_), _) => return None,
        (_, [_, options @ ..]) => (None, options),
        _ => return None,
    };
    let options = match options {
        [] => Vec::new(),
        [options] => {
            let mut read = BTreeMap::new();
            entries(options, &mut read)?;
            // In the order they are written, which the tag keeps.
            let mut order = Vec::new();
            keys(options, &mut order);
            order.into_iter().filter_map(|key| read.remove_entry(&key)).collect()
        }
        _ => return None,
    };
    let read: BTreeMap<String, Expr> = options.iter().cloned().collect();
    let scope = &args[0];
    if !plain(scope) || args.iter().any(changes) {
        return None;
    }
    let mut given: Vec<&Expr> = vec![scope];
    if kind == Link::Caption {
        let [(key, name)] = options.as_slice() else { return None };
        if key != "entry_name" || matches!(&*name.node, ExprNode::Lit { value: Literal::Nil } | ExprNode::If { .. }) {
            return None;
        }
        if !config.plural_by_locale {
            return None;
        }
        given.push(name);
        let source = "raw(__given_0.total_pages < 2 \
            ? t(\"helpers.page_entries_info.one_page.display_entries\", entry_name: I18n.locale.to_s == \"en\" ? __given_1.pluralize(__given_0.size) : __given_1, count: __given_0.total_count) \
            : t(\"helpers.page_entries_info.more_pages.display_entries\", entry_name: I18n.locale.to_s == \"en\" ? __given_1.pluralize(__given_0.size) : __given_1, first: (__given_0.offset_value || 0) + 1, last: (__given_0.offset_value || 0) + __given_0.to_a.size, total: __given_0.total_count))";
        return Some(code(source, &given, e.span));
    }
    // The gem's tag takes these for its own.
    if ["theme", "views_prefix", "template", "current_page", "page", "url"].iter().any(|key| read.contains_key(*key)) || !links_known(&read, config) {
        return None;
    }
    let params = match read.get("params") {
        Some(_) => "__given_1",
        None => "{}",
    };
    let nil = Expr::new(e.span, ExprNode::Lit { value: Literal::Nil });
    given.push(read.get("params").unwrap_or(&nil));
    given.push(read.get("param_name").unwrap_or(&nil));
    let param_name = match read.get("param_name") {
        Some(name) if matches!(&*name.node, ExprNode::Lit { value: Literal::Str { .. } | Literal::Sym { .. } }) => "__given_2".to_string(),
        Some(_) => format!("(__given_2 || {})", config.param_name),
        None => config.param_name.clone(),
    };
    let path = |next: bool| {
        let step = if next { "+" } else { "-" };
        format!("Kaminari::Helpers.page_url(request.path, request.query_parameters, {params}, {param_name}, __given_0.current_page {step} 1)")
    };
    let asked = |next: bool| if next { "__given_0.next_page" } else { "__given_0.prev_page" };
    let source = match kind {
        Link::Anchor(next) => {
            given.push(text?);
            let rel = if next { "next" } else { "prev" };
            let mut pairs = Vec::new();
            for (key, value) in options.iter().filter(|(key, _)| !matches!(key.as_str(), "params" | "param_name")) {
                given.push(value);
                let n = given.len() - 1;
                let sure = key != "rel" || matches!(&*value.node, ExprNode::Lit { value: Literal::Str { .. } | Literal::Sym { .. } });
                let value = if sure { format!("__given_{n}") } else { format!("(__given_{n} || {rel:?})") };
                pairs.push(format!("{key:?}: {value}"));
            }
            if !read.contains_key("rel") {
                pairs.push(format!("rel: {rel:?}"));
            }
            format!("({} ? link_to(__given_3, {}, {}) : nil)", asked(next), path(next), pairs.join(", "))
        }
        Link::Path(next) => format!("({} ? {} : nil)", asked(next), path(next)),
        Link::Url(next) => format!("({} ? \"#{{request.base_url}}#{{{}}}\" : nil)", asked(next), path(next)),
        Link::Rels => {
            let tag = |next: bool| {
                let rel = if next { "next" } else { "prev" };
                format!("#{{{} ? \"<link rel=\\\"{rel}\\\" href=\\\"#{{{}}}\\\">\" : \"\"}}", asked(next), path(next))
            };
            format!("raw(\"{}{}\")", tag(true), tag(false))
        }
        Link::Caption => return None,
    };
    Some(code(&source, &given, e.span))
}

/// The names of a call's options, as written.
fn keys(e: &Expr, out: &mut Vec<String>) {
    match &*e.node {
        ExprNode::Hash { entries, .. } => out.extend(entries.iter().filter_map(|(key, _)| literal(key))),
        _ => e.node.for_each_child(&mut |c| keys(c, out)),
    }
}

const OPTIONS: &[&str] = &[
    "total_pages",
    "current_page",
    "per_page",
    "remote",
    "theme",
    "param_name",
    "params",
    "window",
    "inner_window",
    "outer_window",
    "left",
    "right",
];

fn folder(theme: Option<&str>) -> String {
    match theme {
        Some(theme) => format!("kaminari/{theme}"),
        None => "kaminari".to_string(),
    }
}

/// `beside`: the folder of the app's template for one locale, which Rails looks for ahead of the gem's by locale alone.
fn gem_template(file: &str, source: &str, beside: Option<String>) -> Option<View> {
    let path = format!("{file}.html.erb");
    let shown = match beside {
        Some(folder) => format!("{folder}/{}", path.rsplit('/').next().unwrap_or(&path)),
        None => format!("app/views/{path}"),
    };
    super::view::ingest_template(
        source,
        Path::new(&path),
        &shown,
        super::view::ViewEngine::Erb.compile_fn(),
    )
    .ok()
}

fn is_call(e: &Expr) -> bool {
    matches!(&*e.node, ExprNode::Send { recv: None, method, args, block: None, .. } if method.as_str() == "paginate" && !args.is_empty())
}

fn calls(e: &Expr) -> bool {
    let mut found = false;
    for_each_call(e, &mut |_| found = true);
    found
}

fn for_each_call(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    if is_call(e) {
        f(e);
    }
    e.node.for_each_child(&mut |c| for_each_call(c, f));
}

/// Whether `name` is asked of the template itself.
fn names(e: &Expr, name: &str) -> bool {
    let mut found =
        matches!(&*e.node, ExprNode::Send { recv: None, method, .. } if method.as_str() == name);
    e.node
        .for_each_child(&mut |c| found = found || names(c, name));
    found
}

fn asks_what_is_given(e: &Expr) -> bool {
    let mut found = matches!(&*e.node, ExprNode::Defined { .. }) || matches!(&*e.node, ExprNode::Send { recv: None, method, .. } if matches!(method.as_str(), "local_assigns" | "binding"));
    e.node.for_each_child(&mut |c| found = found || asks_what_is_given(c));
    found
}

/// Whether it asks for one of the gem's own locals, which come from the paginator, or for all of them.
fn asks_for_the_gems(e: &Expr) -> bool {
    let assigns = |e: &Expr| matches!(&*e.node, ExprNode::Send { recv: None, method, .. } if method.as_str() == "local_assigns");
    if let ExprNode::Send { recv: Some(recv), args, .. } = &*e.node
        && assigns(recv)
        && let Some(name) = args.first().and_then(literal)
        && !matches!(name.as_str(), "current_page" | "total_pages" | "per_page" | "remote")
    {
        return args.iter().any(asks_for_the_gems);
    }
    let mut found = assigns(e);
    e.node.for_each_child(&mut |c| found = found || asks_for_the_gems(c));
    found
}

fn changes(e: &Expr) -> bool {
    let mut found = match &*e.node {
        ExprNode::Assign { .. } | ExprNode::OpAssign { .. } | ExprNode::MultiAssign { .. } => true,
        ExprNode::Send { recv: Some(_), method, .. } => {
            let name = method.as_str();
            name.ends_with('!') || matches!(name, "shift" | "pop" | "next" | "delete" | "delete_at" | "push" | "unshift" | "append" | "prepend" | "<<")
        }
        _ => false,
    };
    e.node.for_each_child(&mut |c| found = found || changes(c));
    found
}

/// Reads twice as once: the page asks it for three numbers.
fn plain(e: &Expr) -> bool {
    match &*e.node {
        ExprNode::Ivar { .. } | ExprNode::Var { .. } => true,
        ExprNode::Send {
            recv,
            args,
            block: None,
            ..
        } => args.is_empty() && recv.as_ref().is_none_or(plain),
        _ => false,
    }
}

impl Call {
    fn read(e: &Expr, config: &Config) -> Option<Call> {
        let ExprNode::Send { args, .. } = &*e.node else {
            return None;
        };
        let (scope, options) = args.split_first()?;
        // One that changes something is written more than once, and among the others in the paginator's order.
        if !plain(scope) || args.iter().any(changes) {
            return None;
        }
        let mut read = BTreeMap::new();
        match options {
            [] => {}
            [options] => entries(options, &mut read)?,
            _ => return None,
        }
        if [
            "views_prefix",
            "template",
            "paginator_class",
            "paginator",
            "page",
            "url",
        ]
        .iter()
        .any(|key| read.contains_key(*key))
        {
            return None;
        }
        // Each goes to the templates as a local's name.
        let local = |key: &String| {
            key.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !crate::ruby_core::is_keyword(key)
        };
        if !read.keys().all(local) {
            return None;
        }
        if !links_known(&read, config) {
            return None;
        }
        let theme = match read.get("theme") {
            None => None,
            Some(theme)
                if matches!(
                    &*theme.node,
                    ExprNode::Lit {
                        value: Literal::Nil
                    }
                ) =>
            {
                None
            }
            Some(theme) => Some(literal(theme)?),
        };
        Some(Call {
            theme,
            options: read,
        })
    }
}

/// Whether the page and the `params:` a call gives are what its links end in, and not part of the path.
fn links_known(read: &BTreeMap<String, Expr>, config: &Config) -> bool {
    if let Some(params) = read.get("params") {
        let ExprNode::Hash { entries, .. } = &*params.node else {
            return false;
        };
        // Options of `url_for`, not of the query.
        let query = |key: &Expr| {
            literal(key).is_some_and(|key| {
                !matches!(
                    key.as_str(),
                    "controller"
                        | "action"
                        | "host"
                        | "port"
                        | "protocol"
                        | "only_path"
                        | "anchor"
                        | "script_name"
                        | "format"
                        | "trailing_slash"
                        | "use_route"
                        | "subdomain"
                        | "domain"
                        | "user"
                        | "password"
                        | "original_script_name"
                        | "params"
                )
            })
        };
        if !entries.iter().all(|(key, _)| query(key)) {
            return false;
        }
    }
    let named = read.get("param_name").and_then(literal);
    if named.as_deref().is_some_and(|name| !gem_reads(name) || name.contains("[]")) {
        return false;
    }
    let name = named
        .as_deref()
        .unwrap_or(config.param_name.trim_matches([':', '"', '\'']));
    let mut in_path = vec![name.to_string()];
    // A param given to every link, too: `params: { reader_id: 2 }` changes the path of `/readers/:reader_id/loans`.
    if let Some(ExprNode::Hash { entries, .. }) = read.get("params").map(|params| &*params.node) {
        in_path.extend(entries.iter().filter_map(|(key, _)| literal(key)));
    }
    let by_another_name = read.contains_key("param_name") && named.is_none();
    if by_another_name && config.in_paths.values().any(|routed| config.shown.may_be_by(&config.folder, routed)) {
        return false;
    }
    if in_path.iter().any(|name| {
        config
            .in_paths
            .get(name)
            .is_some_and(|routed| config.shown.may_be_by(&config.folder, routed))
    }) {
        return false;
    }
    true
}

/// `fallbacks = false` and its like turn the backend off.
fn no_fallbacks(line: &str) -> bool {
    line.split_once("fallbacks").is_some_and(|(_, value)| {
        let value = value.split('#').next().unwrap_or_default();
        matches!(value.trim_start_matches([' ', '=']).trim(), "false" | "nil" | "[]")
    })
}

fn plural_by_locale<V: Vfs + ?Sized>(vfs: &V, dir: &Path) -> bool {
    let mut texts: Vec<String> = vfs.read_to_string(&dir.join("config/application.rb")).into_iter().collect();
    for folder in ["config/environments", "config/initializers"] {
        for file in super::app::read_rb_files(vfs, &dir.join(folder)).unwrap_or_default() {
            texts.extend(vfs.read_to_string(&file));
        }
    }
    let lines: Vec<&str> = texts.iter().flat_map(|text| text.lines()).map(str::trim).filter(|line| !line.starts_with('#') && !no_fallbacks(line)).collect();
    let mentions = |what: &str| lines.iter().any(|line| line.contains(what));
    let defaults: Vec<&str> = lines.iter().filter_map(|line| line.split_once("default_locale").map(|(_, value)| value)).collect();
    let not_english = |value: &&str| value.trim_start_matches([' ', '=', ':', '"', '\'']).chars().next().is_some_and(char::is_alphabetic) && !value.contains(":en") && !value.contains("\"en") && !value.contains("'en");
    // `fallbacks = true` falls back to the default locale.
    let falls_back_to_english = lines.iter().any(|line| line.contains("fallbacks") && (line.contains("en") && line.contains('[') || line.contains(":en")))
        || mentions("fallbacks") && (defaults.is_empty() || !defaults.iter().all(not_english));
    let other_locales = vfs.read_dir(&dir.join("config/locales")).unwrap_or_default().iter().any(|path| {
        // `devise.fr.yml`, and a folder that may hold any.
        let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        vfs.is_dir(path) || stem.rsplit('.').next().unwrap_or_default() != "en"
    });
    let own_rules = lines.iter().any(|line| line.contains("inflections(") && !line.contains("inflections(:en)"));
    !own_rules && !(falls_back_to_english && other_locales)
}

fn literal(e: &Expr) -> Option<String> {
    match &*e.node {
        ExprNode::Lit {
            value: Literal::Str { value },
        } => Some(value.clone()),
        ExprNode::Lit {
            value: Literal::Sym { value },
        } => Some(value.as_str().to_string()),
        _ => None,
    }
}

/// The options of a call. One given only at times (`**(name ? { param_name: name } : {})`) is nil at others, as the helper
/// reads a nil one.
fn entries(e: &Expr, out: &mut BTreeMap<String, Expr>) -> Option<()> {
    match &*e.node {
        ExprNode::KeywordSplat { value } => entries(value, out),
        ExprNode::Hash { entries, .. } => {
            for (key, value) in entries {
                // The gem reads its options by Symbols, and lets another key be.
                if !matches!(&*key.node, ExprNode::Lit { value: Literal::Sym { .. } }) {
                    return None;
                }
                out.insert(literal(key)?, value.clone());
            }
            Some(())
        }
        ExprNode::Send {
            recv: Some(recv),
            method,
            args,
            block: None,
            ..
        } if method.as_str() == "merge" => {
            entries(recv, out)?;
            args.iter().try_for_each(|arg| entries(arg, out))
        }
        ExprNode::If {
            cond,
            then_branch,
            else_branch,
        } => {
            let (mut yes, mut no) = (BTreeMap::new(), BTreeMap::new());
            entries(then_branch, &mut yes)?;
            entries(else_branch, &mut no)?;
            if !no.is_empty() || !plain(cond) {
                return None;
            }
            for (key, value) in yes {
                // Not over one the call gave before: the splat would leave that one.
                if out.contains_key(&key) {
                    return None;
                }
                let nil = Expr::new(
                    e.span,
                    ExprNode::Lit {
                        value: Literal::Nil,
                    },
                );
                out.insert(
                    key,
                    Expr::new(
                        e.span,
                        ExprNode::If {
                            cond: cond.clone(),
                            then_branch: value,
                            else_branch: nil,
                        },
                    ),
                );
            }
            Some(())
        }
        _ => None,
    }
}

/// `source`, read as the template's own code at `span`, each `__given_N` the expression given.
fn code(source: &str, given: &[&Expr], span: Span) -> Expr {
    let mut e = super::expr::ingest_ruby_program(source, "<kaminari>")
        .expect("the pagination code is Ruby");
    fn place(e: &mut Expr, given: &[&Expr], span: Span) {
        e.span = span;
        if let ExprNode::Send {
            recv: None, method, ..
        } = &*e.node
            && let Some(n) = method
                .as_str()
                .strip_prefix("__given_")
                .and_then(|n| n.parse::<usize>().ok())
        {
            *e = given[n].clone();
            return;
        }
        e.node.for_each_child_mut(&mut |c| place(c, given, span));
    }
    place(&mut e, given, span);
    match *e.node {
        ExprNode::Seq { mut exprs } if exprs.len() == 1 => exprs.remove(0),
        node => Expr::new(span, node),
    }
}

fn write_calls(e: &mut Expr, themes: &BTreeMap<Option<String>, Theme>, config: &Config) {
    if is_call(e)
        && let Some(call) = Call::read(e, config)
        && let Some(Theme { extra, asks, asks_for_the_gems: false }) = themes.get(&call.theme)
        // One not given is nil in the templates, which is not the same to `local_assigns.key?(:label)`.
        && (!asks || extra.iter().all(|key| call.options.get(key).is_some_and(|value| !matches!(&*value.node, ExprNode::If { .. }))))
        && let ExprNode::Send { args, .. } = &*e.node
    {
        let mut given: Vec<&Expr> = vec![&args[0]];
        let mut asked = |key: &str, default: &str| match call.options.get(key) {
            Some(value)
                if matches!(
                    &*value.node,
                    ExprNode::Lit {
                        value: Literal::Nil
                    }
                ) || matches!(&*value.node, ExprNode::Lit { value: Literal::Bool { value: false } }) && !matches!(default, "nil" | "false") =>
            {
                default.to_string()
            }
            Some(value) => {
                given.push(value);
                let name = format!("__given_{}", given.len() - 1);
                let sure = matches!(&*value.node, ExprNode::Lit { .. } | ExprNode::Hash { .. });
                if sure || matches!(default, "nil" | "false") {
                    name
                } else {
                    format!("({name} || {default})")
                }
            }
            None => default.to_string(),
        };
        let outer = asked("outer_window", &config.outer_window);
        let inner = asked("inner_window", &config.window);
        let (left, right) = (
            asked("left", &config.left),
            asked("right", &config.right),
        );
        let numbers = [
            asked("total_pages", "__given_0.total_pages"),
            asked("current_page", "__given_0.current_page"),
            asked("per_page", "__given_0.limit_value"),
            asked("remote", "false"),
            "request.path".to_string(),
            "request.query_parameters".to_string(),
            asked("params", "{}"),
            asked("param_name", &config.param_name),
            asked("window", &inner),
            left,
            right,
            outer,
        ];
        let extra: String = extra
            .iter()
            .map(|key| format!(", {key}: {}", asked(key, "nil")))
            .collect();
        let source = format!(
            "render(partial: \"{}/paginator\", locals: {{ paginator: Kaminari::Helpers::Paginator.new({}){extra} }})",
            folder(call.theme.as_deref()),
            numbers.join(", ")
        );
        *e = code(&source, &given, e.span);
        return;
    }
    e.node
        .for_each_child_mut(&mut |c| write_calls(c, themes, config));
}

/// A theme's template, its own names read from the paginator.
fn write_template(e: &mut Expr, folder: &str, extra: &BTreeSet<String>) {
    let span = e.span;
    // `_buf = _buf + paginator.render do … end`: the block writes the buffer itself.
    if let ExprNode::Assign { value, .. } = &*e.node
        && let Some(body) = rendered_block(value)
    {
        let mut body = body.clone();
        write_template(&mut body, folder, extra);
        let mut shown = code("if paginator.many?\n  __given_0\nend", &[&body], span);
        shown.leading_blank_line = e.leading_blank_line;
        *e = shown;
        return;
    }
    let ExprNode::Send {
        recv, method, args, ..
    } = &mut *e.node
    else {
        e.node
            .for_each_child_mut(&mut |c| write_template(c, folder, extra));
        return;
    };
    if recv.is_none() {
        let name = method.as_str().to_string();
        if matches!(name.as_str(), "each_page" | "each_relevant_page") {
            *method = Symbol::from("each_page");
            *recv = Some(code("paginator", &[], span));
        } else if args.is_empty() && matches!(name.as_str(), "current_page" | "total_pages" | "per_page" | "remote") {
            *e = code(&format!("paginator.{name}"), &[], span);
            return;
        } else if let Some((tag, page)) = name.strip_suffix("_tag").and_then(|tag| TAGS.iter().find(|(own, _)| *own == tag)) {
            let paginator = if page.is_none() { "paginator.gap" } else { "paginator" };
            let url = page.map(|page| format!(", url: paginator.url_of({page})")).unwrap_or_default();
            let shown = if *tag == "page" { ", page: __given_0" } else { "" };
            let extra: String = extra.iter().map(|key| format!(", {key}: {key}")).collect();
            let source = format!("render(partial: \"{folder}/{tag}\", locals: {{ paginator: {paginator}{shown}{url}{extra} }})");
            let mut of_page = args.first().cloned();
            if let Some(page) = &mut of_page {
                write_template(page, folder, extra_none());
            }
            if *tag == "page" && of_page.is_none() {
                return;
            }
            let source = source.replace("url_of(page.number)", "url_of(__given_0.number)");
            let given: Vec<&Expr> = of_page.iter().collect();
            *e = code(&source, &given, span);
            return;
        }
        // A page is shown by its number.
        if matches!(name.as_str(), "link_to" | "link_to_if" | "link_to_unless" | "content_tag" | "raw" | "safe_join") {
            args.iter_mut().filter(|arg| is_page(arg)).for_each(|arg| *arg = code("__given_0.to_s", &[&arg.clone()], span));
        }
    } else if recv.as_ref().is_some_and(|r| matches!(&*r.node, ExprNode::Send { recv: None, method, .. } if method.as_str() == "tag")) {
        args.iter_mut().filter(|arg| is_page(arg)).for_each(|arg| *arg = code("__given_0.to_s", &[&arg.clone()], span));
    }
    e.node
        .for_each_child_mut(&mut |c| write_template(c, folder, extra));
}

/// Kaminari raises on the first page's link for a name with anything else (`page-number`).
fn gem_reads(param_name: &str) -> bool {
    param_name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.[]".contains(c))
}

fn extra_none() -> &'static BTreeSet<String> {
    static NONE: BTreeSet<String> = BTreeSet::new();
    &NONE
}

fn is_page(e: &Expr) -> bool {
    match &*e.node {
        ExprNode::Send {
            recv: None,
            method,
            args,
            ..
        } => args.is_empty() && matches!(method.as_str(), "page" | "current_page"),
        ExprNode::Var { name, .. } => name.as_str() == "page",
        _ => false,
    }
}

fn rendered_block(e: &Expr) -> Option<&Expr> {
    let ExprNode::Send {
        recv,
        method,
        args,
        block,
        ..
    } = &*e.node
    else {
        return None;
    };
    let paginator = |r: &Expr| match &*r.node {
        ExprNode::Send {
            recv: None,
            method,
            args,
            ..
        } => args.is_empty() && method.as_str() == "paginator",
        ExprNode::Var { name, .. } => name.as_str() == "paginator",
        _ => false,
    };
    if method.as_str() == "render"
        && recv.as_ref().is_some_and(paginator)
        && let Some(block) = block
        && let ExprNode::Lambda { body, .. } = &*block.node
    {
        return Some(body);
    }
    recv.as_ref()
        .and_then(rendered_block)
        .or_else(|| args.iter().find_map(rendered_block))
}

impl Config {
    /// None for a setting that is no literal here.
    fn read<V: Vfs + ?Sized>(vfs: &V, dir: &Path) -> Option<Config> {
        let mut config = Config {
            window: "4".into(),
            outer_window: "0".into(),
            left: "0".into(),
            right: "0".into(),
            param_name: ":page".into(),
            plural_by_locale: true,
            in_paths: BTreeMap::new(),
            shown: ShownFrom::default(),
            folder: String::new(),
        };
        config.plural_by_locale = plural_by_locale(vfs, dir);
        let folder = dir.join("config/initializers");
        if !vfs.is_dir(&folder) {
            return Some(config);
        }
        for file in super::app::read_rb_files(vfs, &folder).ok()? {
            let Ok(text) = vfs.read_to_string(&file) else {
                continue;
            };
            for (name, value) in
                super::app::kaminari_settings(text.as_bytes(), &file.display().to_string())
            {
                let number = super::app::integer_literal(&value).map(|n| n.to_string());
                let slot = match name.as_str() {
                    "window" => &mut config.window,
                    "outer_window" => &mut config.outer_window,
                    "left" => &mut config.left,
                    "right" => &mut config.right,
                    "param_name"
                        if value.starts_with([':', '"', '\''])
                            && !value.contains("[]")
                            && gem_reads(value.trim_matches([':', '"', '\''])) =>
                    {
                        config.param_name = value;
                        continue;
                    }
                    "params_on_first_page" if value == "false" => continue,
                    "param_name" | "params_on_first_page" => return None,
                    _ => continue,
                };
                *slot = number?;
            }
        }
        Some(config)
    }
}
