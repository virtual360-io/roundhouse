//! `form.date_select :due` and `select_date @day`, over `ViewHelpers.date_select_html`: what a call's options make of the
//! three selects, worked out here as far as it is written in the call.
//!
//! ```erb
//! <%= form.date_select :due, { discard_day: true, start_year: 2020 }, { class: "d" } %>
//! ```
//!
//! Reported: an option with no literal where the shape turns on it, `default:`, `selected:`, `disabled:` among the
//! options, a format of the app's own (`month_format_string:`, `year_format:`), and month names of a locale that is not
//! Rails' English.

use crate::expr::{Expr, ExprNode, Literal};
use crate::i18n::Catalog;

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// A bound that is not given, as no year is: 0 is one.
pub const NO_YEAR: i64 = -1_000_000;

pub struct DateSelect {
    /// The parts in the order shown, `1` the year, `2` the month and `3` the day; `a`, `b` and `c` are the same, hidden.
    pub layout: String,
    /// The twelve months' texts, `|` between them.
    pub months: String,
    /// The text of the first option of the year, the month and the day, `|` between them; empty with no prompt.
    pub prompts: String,
    pub blank: bool,
    pub two_digits: bool,
    pub separator: String,
    pub prefix: String,
    pub first_year: Option<Expr>,
    pub last_year: Option<Expr>,
    pub html: Vec<(Expr, Expr)>,
    pub disabled: bool,
}

fn symbol(e: &Expr) -> Option<&str> {
    match &*e.node {
        ExprNode::Lit { value: Literal::Sym { value } } => Some(value.as_str()),
        _ => None,
    }
}

fn entries(e: Option<&Expr>) -> Option<Vec<(Expr, Expr)>> {
    match e.map(|e| &*e.node) {
        None => Some(Vec::new()),
        Some(ExprNode::Hash { entries, .. }) => Some(entries.clone()),
        Some(_) => None,
    }
}

fn flag(e: &Expr) -> Option<bool> {
    match &*e.node {
        ExprNode::Lit { value: Literal::Bool { value } } => Some(*value),
        ExprNode::Lit { value: Literal::Nil } => Some(false),
        _ => None,
    }
}

fn nil(e: &Expr) -> bool {
    matches!(&*e.node, ExprNode::Lit { value: Literal::Nil })
}

/// Whether the app's every lookup of `key` answers Rails' own English.
fn rails_english(catalog: &Catalog, key: &str) -> bool {
    let own = |c: &Catalog| c.opaque.contains(key) || c.lookup(key).is_some();
    let rails = Catalog::rails_default();
    catalog.others.is_empty()
        && catalog.available_unknown.is_none()
        && matches!(catalog.locale.as_str(), "" | "en")
        && (!own(catalog) || catalog.values.get(key) == rails.values.get(key) && catalog.lookup(key) == rails.lookup(key))
}

/// `options` and `html` of a call; `form` is a builder's `date_select`, which has its own name.
pub fn read(options: Option<&Expr>, html: Option<&Expr>, form: bool, catalog: &Catalog) -> Result<DateSelect, &'static str> {
    let options = entries(options).ok_or("options that are not a Hash literal are read by Rails at render")?;
    let html = entries(html).ok_or("html options that are not a Hash literal are read by Rails at render")?;
    let mut order: Option<Vec<usize>> = None;
    let mut discard = [false; 3];
    let (mut blank, mut two_digits, mut numbers, mut short, mut with_numbers) = (false, false, false, false, false);
    let mut prompt: Option<Option<String>> = None;
    let mut out = DateSelect {
        layout: String::new(),
        months: String::new(),
        prompts: String::new(),
        blank: false,
        two_digits: false,
        separator: String::new(),
        prefix: "date".to_string(),
        first_year: None,
        last_year: None,
        html: Vec::new(),
        disabled: false,
    };
    let part = |name: &str| ["year", "month", "day"].iter().position(|p| *p == name);
    for (key, value) in &options {
        let key = symbol(key).ok_or("an option keyed by anything but a Symbol literal is not modeled")?;
        let on = || flag(value).ok_or("an option that turns a part on or off is modeled as a literal true, false or nil alone");
        match key {
            "order" => {
                let ExprNode::Array { elements, .. } = &*value.node else {
                    return Err("an `order:` that is not a literal list of Symbols is not modeled");
                };
                let parts: Option<Vec<usize>> = elements.iter().map(|e| symbol(e).and_then(part)).collect();
                let parts = parts.ok_or("an `order:` that is not a literal list of Symbols is not modeled")?;
                if (0..3).any(|p| parts.iter().filter(|q| **q == p).count() > 1) {
                    return Err("an `order:` that names a part twice is not modeled");
                }
                order = Some(parts);
            }
            "discard_year" | "discard_month" | "discard_day" => discard[part(&key[8..]).unwrap_or(0)] = on()?,
            "include_blank" => blank = on()?,
            "use_two_digit_numbers" => two_digits = on()?,
            "use_month_numbers" => numbers = on()?,
            "use_short_month" => short = on()?,
            "add_month_numbers" => with_numbers = on()?,
            "prompt" => match &*value.node {
                ExprNode::Lit { value: Literal::Str { value } } if !value.contains('|') => prompt = Some(Some(value.clone())),
                _ => prompt = on().map_err(|_| "a `prompt:` that is not true or a String literal is not modeled")?.then_some(None),
            },
            "date_separator" => match &*value.node {
                ExprNode::Lit { value: Literal::Str { value } } => out.separator = value.clone(),
                _ if nil(value) => {}
                _ => return Err("a `date_separator:` that is not a String literal is not modeled"),
            },
            "prefix" if !form => match &*value.node {
                ExprNode::Lit { value: Literal::Str { value } } if value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                    out.prefix = value.clone()
                }
                _ => return Err("a `prefix:` that is not a plain String literal is not modeled"),
            },
            "start_year" if !nil(value) => out.first_year = Some(value.clone()),
            "end_year" if !nil(value) => out.last_year = Some(value.clone()),
            "start_year" | "end_year" => {}
            _ => return Err("only `order:`, `start_year:`, `end_year:`, `discard_…:`, `include_blank:`, `prompt:`, `date_separator:` and the month names' options are modeled"),
        }
    }
    if order.is_none() && !rails_english(catalog, "date.order") {
        return Err("the order of the parts is the locale's own: name it with `order:`");
    }
    let shown = order.unwrap_or_else(|| vec![0, 1, 2]);
    discard[0] |= !shown.contains(&0);
    discard[1] |= !shown.contains(&1);
    discard[2] |= discard[1] || !shown.contains(&2);
    let mut parts = shown.clone();
    for part in [2, 1, 0] {
        if !shown.contains(&part) {
            parts.insert(0, part);
        }
    }
    out.layout = parts.iter().map(|p| if discard[*p] { ["a", "b", "c"][*p] } else { ["1", "2", "3"][*p] }).collect();
    let named = !numbers && !two_digits && !discard[1];
    let key = if short { "date.abbr_month_names" } else { "date.month_names" };
    if named && !rails_english(catalog, key) {
        return Err("the months' names are a locale's own: `use_month_numbers: true` has none");
    }
    let months: Vec<String> = (1..=12)
        .map(|n| {
            let name = if short { &MONTHS[n - 1][..3] } else { MONTHS[n - 1] };
            match (numbers, two_digits, with_numbers) {
                (true, ..) => n.to_string(),
                (_, true, _) => format!("{n:02}"),
                (.., true) => format!("{n} - {name}"),
                _ => name.to_string(),
            }
        })
        .collect();
    out.months = months.join("|");
    out.prompts = match prompt {
        None => String::new(),
        Some(Some(text)) => [text.as_str(); 3].join("|"),
        Some(None) if ["year", "month", "day"].iter().all(|p| rails_english(catalog, &format!("datetime.prompts.{p}"))) => "Year|Month|Day".to_string(),
        Some(None) => return Err("the prompts are a locale's own: give the text with `prompt:`"),
    };
    out.blank = blank;
    out.two_digits = two_digits;
    for (key, value) in &html {
        let key = symbol(key).ok_or("an html option keyed by anything but a Symbol literal is not modeled")?;
        if matches!(key, "id" | "name") {
            return Err("an html `id:` or `name:` is not modeled: Rails builds each select's own from the field");
        }
        if key == "disabled" {
            out.disabled = flag(value).ok_or("a `disabled:` that is not a literal true, false or nil is not modeled")?;
        }
    }
    out.html = html;
    Ok(out)
}

/// Why a builder's `date_select` has no lowering, or none for the forms it has.
pub fn form_refusal(args: &[Expr], catalog: &Catalog) -> Option<&'static str> {
    let field = args.first().map(|a| &*a.node);
    if !matches!(field, Some(ExprNode::Lit { value: Literal::Sym { .. } | Literal::Str { .. } })) {
        return Some("a field name that is not a Symbol or String literal names no attribute the lowering can render");
    }
    if args.len() > 3 {
        return Some("arguments past the options and html options are not modeled");
    }
    read(args.get(1), args.get(2), true, catalog).err()
}

/// The same of a bare `select_date`.
pub fn bare_refusal(args: &[Expr], catalog: &Catalog) -> Option<&'static str> {
    if args.len() > 3 {
        return Some("arguments past the options and html options are not modeled");
    }
    match args.first().map(|a| &*a.node) {
        Some(ExprNode::Hash { .. }) => return Some("a date given as a Hash of its parts is not modeled"),
        Some(ExprNode::Splat { .. } | ExprNode::Lit { value: Literal::Int { .. } | Literal::Str { .. } }) => return Some("a value that is no date is not modeled"),
        _ => {}
    }
    read(args.get(1), args.get(2), false, catalog).err()
}
