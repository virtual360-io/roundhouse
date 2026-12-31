//! HAML template compiler (Mastodon subset — see roundhouse#59).
//!
//! Like [`crate::erb`], this compiles a template to the `_buf`-append Ruby
//! shape (`_buf = ""` … `_buf = _buf + EXPR` … `_buf`) plus a segment map,
//! so the result flows through the shared `ingest_template` view pipeline
//! unchanged. The difference from ERB is structural: HAML is
//! indentation-nested with no explicit `<% end %>`, so the compiler walks
//! lines against an **indentation stack** of open frames, each of which
//! knows how to close when the indentation drops (an element emits its
//! `</tag>`, a Ruby block emits `end`, an output block emits `end).to_s`).
//!
//! Scope is the disciplined subset Mastodon actually uses: `%tag`,
//! `.class`/`#id` shortcuts, `{…}` Ruby-hash attributes (via the runtime
//! `haml_attrs` helper), `=`/`-` output & silent code (incl. `… do |x|`
//! blocks and `if/else` middle markers), `#{}` text interpolation, the
//! `:ruby` / `:javascript` / `:css` / `:plain` filters, `(…)` html attrs,
//! multiline `|`, doctypes, and `-#` / `/` comments. Object refs and the
//! other filters are recorded as a survey gap rather than mis-compiled.

use crate::ingest::prism_api::PrismLocation;
use crate::erb::{ErbSegment, interpolation_end, is_block_expr, is_unescaped_call, opens_passthrough_block, ruby_string_literal};

/// HTML void elements: rendered without a close tag and never opening a
/// child frame.
pub(crate) const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Byte width of `s`'s leading ASCII/Unicode whitespace — the amount
/// `trim()`/`trim_start()` strips off the front. Callers that pass a
/// post-trim expression to a span-mapped helper (`output`/`silent`) add
/// this to the pre-trim `e_start` so the mapped range starts at the
/// expression's real first byte rather than at the marker (`=`/`-`/…)
/// itself — otherwise `=  expr` (2+ spaces after the marker) maps every
/// offset too early by the stripped width (roundhouse#1048).
fn leading_ws_len(s: &str) -> usize {
    s.len() - s.trim_start().len()
}

/// Ruby control-flow continuations: at the same indent as their opener,
/// they continue the block (emit inline, keep the frame) rather than
/// closing it.
pub(crate) fn is_middle_marker(code: &str) -> bool {
    let head = code.trim_start();
    for kw in ["else", "elsif", "when", "in", "rescue", "ensure"] {
        if head == kw || head.starts_with(&format!("{kw} ")) {
            return true;
        }
    }
    false
}

/// How an open frame closes when the indentation drops below it.
pub(crate) enum Close {
    /// An HTML element — emit `</tag>` as buffer text.
    Tag(String),
    /// A Ruby control block (`- if`, `- each do`, …) — emit `end`.
    RubyEnd,
    /// An output block (`= form_with … do |f|`) — emit `end).to_s`.
    OutputEnd,
    /// Arbitrary trailing text (HTML-comment `-->`).
    Text(String),
    /// Nothing (`-#` skip, `:ruby` / unsupported-filter capture).
    Nothing,
}

/// How child lines (more indented than this frame) are handled.
#[derive(PartialEq)]
pub(crate) enum Capture {
    /// Normal HAML nesting.
    None,
    /// `:ruby` filter — children are raw Ruby statements.
    RawRuby,
    /// `-#` comment / unsupported filter — children are dropped.
    Skip,
}

pub(crate) struct Frame {
    pub(crate) indent: usize,
    pub(crate) close: Close,
    pub(crate) capture: Capture,
    /// Ruby control block — eligible to be continued by an `else`/`when`/…
    /// middle marker at the same indent.
    pub(crate) ruby_block: bool,
    pub(crate) space: Space,
}

/// The newlines Haml writes around what a line makes.
#[derive(Default)]
pub(crate) struct Space {
    /// `%tag<`: none at the start and end of what is inside, nor after an `= expr` there.
    tight: bool,
    after: bool,
    /// `- if`: the newline that ends one of its two branches is what a `%tag>` after it takes away.
    branches: bool,
    before_else: Vec<usize>,
}

/// Compile HAML source to the `_buf`-append Ruby program.
pub fn compile_haml(source: &str) -> String {
    compile_haml_mapped(source).0
}

/// As [`compile_haml`], plus the compiled-Ruby ↔ template segment map
/// (see [`ErbSegment`]) the view pipeline uses to translate spans back to
/// template coordinates.
pub fn compile_haml_mapped(source: &str) -> (String, Vec<ErbSegment>) {
    let mut c = Compiler {
        out: String::new(),
        map: Vec::new(),
        stack: Vec::new(),
        spaces: Vec::new(),
        spaces_end: 0,
        children: false,
    };
    c.out.push_str("_buf = \"\"\n");

    let lines = split_lines(source);
    let mut unit = None;
    let mut adopters = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let at = i;
        let (line_start, line) = lines[i];
        i += 1;
        let indent = line.len() - line.trim_start().len();
        let content = line.trim_start();
        if content.is_empty() {
            continue;
        }

        // Inside a `-#` comment, deeper lines are dropped without HAML parsing.
        if c.stack.last().is_some_and(|top| top.capture != Capture::None && indent > top.indent) {
            continue;
        }

        if indent > 0 {
            unit.get_or_insert(indent);
        }

        if let Some(name) = content.strip_prefix(':') {
            c.close_to(indent, false);
            let end = lines[i..].iter().position(|(_, l)| !l.trim().is_empty() && leading_ws_len(l) <= indent).map_or(lines.len(), |n| i + n);
            let first = lines[i..end].iter().find(|(_, l)| !l.trim().is_empty()).map_or(0, |(_, l)| leading_ws_len(l));
            c.filter(name.trim(), &lines[i..end], indent + *unit.get_or_insert(first.saturating_sub(indent)));
            i = end;
            continue;
        }

        let mut content = content.to_string();
        let mut joined = false;
        // `a, |` over several lines, each ending in the bar.
        if is_piped(&content) {
            content.truncate(content.trim_end().len() - 1);
            while let Some((_, next)) = lines.get(i) {
                let next = next.trim();
                if !next.is_empty() && !is_piped(next) {
                    break;
                }
                content.push_str(next.strip_suffix('|').unwrap_or(next));
                joined = true;
                i += 1;
            }
        }
        // A tag's `{…}` or `(…)` may close lines below, whatever their indentation.
        if is_element(&content) {
            let mut raw = content.clone();
            content = without_attribute_comments(&raw);
            while let Some(joint) = parse_element_head(&content).open {
                let Some((_, next)) = lines.get(i) else {
                    unsupported("haml attributes that don't close");
                    break;
                };
                raw.push(joint);
                raw.push_str(next.trim_start());
                content = without_attribute_comments(&raw);
                joined = true;
                i += 1;
            }
        }
        // Trailing-comma Ruby continuations (`= react_component :video,`, `%p= t key,`). The joined code maps to the
        // first line's range (spans clamp, below, once the line is compiled).
        if ruby_tail_can_continue(&content) {
            while content.trim_end().ends_with(',') && i < lines.len() {
                let (_, cont_line) = lines[i];
                i += 1;
                content.truncate(content.trim_end().len());
                content.push(' ');
                content.push_str(cont_line.trim());
                joined = true;
            }
        }

        let code = content.strip_prefix('-').filter(|c| !c.starts_with('#')).map(str::trim_start);
        let middle = code.is_some_and(is_middle_marker);
        c.close_to(indent, middle);
        if code.is_some_and(|code| code.trim() == "else") && c.spaces_end == c.out.len() {
            let spaces = std::mem::take(&mut c.spaces);
            if let Some(top) = c.stack.last_mut() {
                top.space.before_else = spaces;
            }
        }
        c.children = has_children(&lines, i, indent);
        if code.is_some() && c.children && takes_space_before(&lines[i..], indent) {
            c.strip();
        }
        let map_start = c.map.len();
        c.line(&content, indent, line_start);
        if let Some(code) = code.filter(|_| !middle) {
            let frame = Frame { indent, close: Close::RubyEnd, capture: Capture::None, ruby_block: false, space: Space::default() };
            match opens_passthrough_block(code) {
                true if !has_children(&lines, i, indent) => {
                    if let Some(adopter) = adopter(&lines, i, indent, &adopters) {
                        c.stack.pop();
                        adopters.push(adopter);
                    }
                }
                false if adopters.contains(&at) => c.stack.push(frame),
                _ => {}
            }
        }
        if joined {
            // The segments this line pushed were sized from the JOINED
            // string, so `e_end` can run past the first source line's
            // end (roundhouse#1048) — clamp it back so a translated
            // offset never lands on bytes the continuation's own
            // indentation/newline folding invented.
            let first_line_end = (line_start + line.len()) as u32;
            for seg in &mut c.map[map_start..] {
                seg.e_start = seg.e_start.min(first_line_end);
                seg.e_end = seg.e_end.min(first_line_end);
            }
        }
    }

    while let Some(f) = c.stack.pop() {
        c.close(f);
    }
    c.out.push_str("_buf\n");
    (c.out, c.map)
}

/// Does the first line under `- code` begin with a `%tag>`?
fn takes_space_before(below: &[(usize, &str)], indent: usize) -> bool {
    let Some((n, (_, line))) = below.iter().enumerate().find(|(_, (_, l))| !l.trim().is_empty()).filter(|(_, (_, l))| leading_ws_len(l) > indent) else {
        return false;
    };
    let content = line.trim_start();
    if content.starts_with('-') && !content.starts_with("-#") {
        return takes_space_before(&below[n + 1..], leading_ws_len(line));
    }
    is_element(content) && parse_element_head(content).outer
}

fn has_children(lines: &[(usize, &str)], next: usize, indent: usize) -> bool {
    lines[next..].iter().find(|(_, l)| !l.trim().is_empty()).is_some_and(|(_, l)| leading_ws_len(l) > indent)
}

/// `- xs.each do |x|` with `- y = x` beside it, not under it, and the block's lines under that one: Haml writes an `end`
/// after whatever a `-` line has under it, so it is the later line that closes the block.
fn adopter(lines: &[(usize, &str)], next: usize, indent: usize, taken: &[usize]) -> Option<usize> {
    let mut open = 0;
    for (n, (_, line)) in lines.iter().enumerate().skip(next).filter(|(_, (_, l))| !l.trim().is_empty()) {
        match leading_ws_len(line) {
            deeper if deeper > indent => continue,
            shallower if shallower < indent => return None,
            _ => {}
        }
        let Some(code) = line.trim_start().strip_prefix('-').filter(|c| !c.starts_with('#')) else { continue };
        if is_middle_marker(code) {
            return None;
        }
        match (opens_passthrough_block(code), has_children(lines, n + 1, indent) && !code.trim_end().ends_with(',')) {
            (true, false) => open += 1,
            (false, true) if open > 0 => open -= 1,
            (false, true) if !taken.contains(&n) => return Some(n),
            _ => {}
        }
    }
    None
}

fn is_piped(line: &str) -> bool {
    line.trim_end().strip_suffix('|').is_some_and(|l| l.ends_with(' ') && !is_block_expr(line))
}

/// Where the first comment of `code` starts, a `#` in a string or in `%q(…)` not being one.
fn comment_in(code: &str) -> Option<usize> {
    // Not `code` alone: a `{` there would open a block.
    let source = format!("_ = {code}");
    ruby_prism::parse(source.as_bytes()).comments().map(|c| c.location().start_offset() - 4).min()
}

fn without_comment(code: &str) -> &str {
    code.contains('#').then(|| comment_in(code)).flatten().map_or(code, |at| &code[..at])
}

/// A tag's line without the comments in its `{…}`, one of which would swallow the line joined to it.
fn without_attribute_comments(content: &str) -> String {
    let mut content = content.to_string();
    let Some(at) = attributes_at(&content).filter(|at| content[*at..].contains('#')) else { return content };
    let mut from = at;
    while let Some(comment) = comment_in(&content[at..]).map(|n| at + n).filter(|n| *n >= from) {
        if interpolation_end(&format!("#{}", &content[at..comment])).is_some() {
            break;
        }
        let end = content[comment..].find('\n').map_or(content.len(), |n| comment + n);
        content.replace_range(comment..end, "");
        from = comment;
    }
    content
}

/// Where a tag's `{…}` starts.
fn attributes_at(content: &str) -> Option<usize> {
    let run = |b: &u8| is_class_char(*b) || matches!(b, b'%' | b'.' | b'#');
    let mut at = content.bytes().take_while(run).count();
    if content[at..].starts_with('(') {
        at += 1 + html_attributes(&content[at + 1..])?.1;
    }
    content[at..].starts_with('{').then_some(at)
}

fn is_element(content: &str) -> bool {
    match content.as_bytes() {
        [b'%', ..] => true,
        [b'.' | b'#', next, ..] => is_class_char(*next),
        _ => false,
    }
}

fn unsupported(message: impl Into<String>) {
    crate::ingest::survey::record(&crate::ingest::IngestError::Unsupported { file: String::new(), message: message.into() });
}

pub(crate) struct Compiler {
    pub(crate) out: String,
    pub(crate) map: Vec<ErbSegment>,
    pub(crate) stack: Vec<Frame>,
    /// Where the newlines are that end what is written so far, valid while `out` ends at `spaces_end`.
    pub(crate) spaces: Vec<usize>,
    pub(crate) spaces_end: usize,
    /// Whether the line has others under it.
    pub(crate) children: bool,
}

const SPACE: &str = "_buf = _buf + \"\\n\"\n";

impl Compiler {
    /// Append a static buffer text chunk (no segment — synthesized glue).
    pub(crate) fn text(&mut self, s: &str) {
        self.out.push_str("_buf = _buf + ");
        self.out.push_str(&ruby_string_literal(s));
        self.out.push('\n');
    }

    /// Append a template-derived buffer text chunk, mapped back to its
    /// source range so text diagnostics attribute correctly.
    pub(crate) fn text_mapped(&mut self, s: &str, e_start: usize, e_end: usize) {
        self.out.push_str("_buf = _buf + ");
        let c_start = self.out.len();
        self.out.push_str(&ruby_string_literal(s));
        self.seg(c_start, e_start, e_end);
        self.out.push('\n');
    }

    /// Emit raw Ruby code (a `- code` line / `:ruby` body line), mapped to
    /// its template range.
    pub(crate) fn code(&mut self, code: &str, e_start: usize) {
        let c_start = self.out.len();
        self.out.push_str(code);
        self.seg(c_start, e_start, e_start + code.len());
        self.out.push('\n');
    }

    pub(crate) fn seg(&mut self, c_start: usize, e_start: usize, e_end: usize) {
        self.map.push(ErbSegment {
            c_start: c_start as u32,
            c_end: self.out.len() as u32,
            e_start: e_start as u32,
            e_end: e_end as u32,
        });
    }

    /// Close every frame at or below `indent`. A middle marker
    /// (`else`/`when`/…) at the same indent as a Ruby block keeps that
    /// block open so the marker continues it.
    pub(crate) fn close_to(&mut self, indent: usize, middle: bool) {
        while let Some(top) = self.stack.last() {
            if top.indent < indent {
                break;
            }
            if middle && top.indent == indent && top.ruby_block {
                break;
            }
            let f = self.stack.pop().unwrap();
            self.close(f);
        }
    }

    fn close(&mut self, f: Frame) {
        if f.space.tight {
            self.strip();
        }
        let spaces = if self.spaces_end == self.out.len() { std::mem::take(&mut self.spaces) } else { Vec::new() };
        self.emit_close(&f);
        if f.space.branches {
            self.spaces = spaces.into_iter().chain(f.space.before_else).collect();
            self.spaces_end = self.out.len();
        }
        if f.space.after {
            self.space();
        }
    }

    fn space(&mut self) {
        self.spaces = vec![self.out.len()];
        self.out.push_str(SPACE);
        self.spaces_end = self.out.len();
    }

    /// The newlines just written, taken back. Blanked, not cut out: the map holds offsets into what follows.
    fn strip(&mut self) {
        if self.spaces_end == self.out.len() {
            for at in std::mem::take(&mut self.spaces) {
                self.out.replace_range(at..at + SPACE.len() - 1, &" ".repeat(SPACE.len() - 1));
            }
        }
    }

    /// Whether the innermost tag is a `%tag<`.
    fn tight(&self) -> bool {
        self.stack.iter().rev().find(|f| matches!(f.close, Close::Tag(_))).is_some_and(|f| f.space.tight)
    }

    pub(crate) fn emit_close(&mut self, f: &Frame) {
        match &f.close {
            Close::Tag(tag) => self.text(&format!("</{tag}>")),
            Close::RubyEnd => self.out.push_str("end\n"),
            Close::OutputEnd => self.out.push_str("end).to_s\n"),
            Close::Text(t) => self.text(t),
            Close::Nothing => {}
        }
    }

    /// Compile one (already continuation-joined) HAML line.
    fn line(&mut self, content: &str, indent: usize, line_start: usize) {
        let e_base = line_start + indent;
        let first = content.as_bytes()[0];

        // `-#` HAML comment — drop the line and any nested block.
        if content.starts_with("-#") {
            self.spaces_end = usize::MAX;
            self.stack.push(Frame {
                indent,
                close: Close::Nothing,
                capture: Capture::Skip,
                ruby_block: false,
                space: Space::default(),
            });
            return;
        }

        // What a marker of `n` bytes is followed by, and where that starts.
        let after = |n: usize| {
            let rest = &content[n..];
            (rest.trim(), e_base + n + leading_ws_len(rest))
        };
        let text_follows = |rest: &str| rest.starts_with(' ') || rest.starts_with("#{");
        match first {
            b'!' if content.starts_with("!!!") => {
                // `!!! XML` is for XHTML alone.
                if !content[3..].trim().to_ascii_lowercase().starts_with("xml") {
                    self.text("<!DOCTYPE html>");
                    self.space();
                }
            }
            b'/' => self.comment(after(1), indent),
            b'&' | b'!' if content[1..].starts_with("==") => self.line_of_text(after(3), first == b'!'),
            b'&' | b'!' if content[1..].starts_with(['=', '~']) => {
                let (expr, at) = after(2);
                self.script(expr, first == b'!', indent, at)
            }
            b'&' | b'!' if text_follows(&content[1..]) => self.line_of_text(after(1), first == b'!'),
            b'=' if content.starts_with("==") => self.line_of_text(after(2), false),
            b'=' | b'~' => {
                let (expr, at) = after(1);
                self.script(expr, false, indent, at)
            }
            b'-' => {
                let (code, at) = after(1);
                self.silent(code, indent, at)
            }
            _ if is_element(content) => self.element(content, indent, e_base),
            // `\` escapes the first char so a literal line can begin with `%`/`=`/etc.
            b'\\' => self.line_of_text((&content[1..], e_base + 1), false),
            _ => self.line_of_text((content, e_base), false),
        }
    }

    fn plain(&mut self, text: &str, (start, end): (usize, usize)) {
        self.out.push_str("_buf = _buf + ");
        let c_start = self.out.len();
        self.out.push_str(&plain_literal(text));
        self.seg(c_start, start, end);
        self.out.push('\n');
    }

    fn line_of_text(&mut self, text: (&str, usize), raw: bool) {
        self.written(text, raw);
        // Haml reads text with a `#{…}` as a script, after which a `%tag<` writes no newline.
        if !(self.tight() && interpolations(text.0).iter().any(|(_, read)| read.is_some())) {
            self.space();
        }
    }

    fn script(&mut self, expr: &str, raw: bool, indent: usize, at: usize) {
        self.output(expr, raw, indent, at);
        if !self.children && !self.tight() {
            self.space();
        }
    }

    /// Text as HTML, whose `#{…}` are escaped unless `raw`.
    fn written(&mut self, (text, at): (&str, usize), raw: bool) {
        for (before, read) in interpolations(text) {
            if !before.1.is_empty() {
                let start = at + before.0;
                self.plain(&before.1, (start, start + before.1.len()));
            }
            if let Some((start, read)) = read.filter(|(_, read)| !read.trim().is_empty()) {
                self.expression(read, raw, (at + start, at + start + read.len()));
            }
        }
    }

    /// An expression whose end is on a line of its own, so that a comment in it can't take the parentheses along.
    fn expression(&mut self, expr: &str, raw: bool, (start, end): (usize, usize)) {
        let raw = raw && !is_unescaped_call(expr);
        self.out.push_str(if raw { "_buf = _buf + (raw((" } else { "_buf = _buf + (" });
        let c_start = self.out.len();
        self.out.push_str(expr);
        self.seg(c_start, start, end);
        self.out.push_str(if raw { "\n))).to_s\n" } else { "\n).to_s\n" });
    }

    /// `/ text`, `/` over children, and `/[if IE]`.
    fn comment(&mut self, (line, at): (&str, usize), indent: usize) {
        let rest = line;
        let revealed = rest.starts_with("![");
        let rest = if revealed { &rest[1..] } else { rest };
        let (open, close, rest) = match rest.strip_prefix('[').and_then(condition) {
            Some((condition, rest)) if revealed => (format!("<!--[{condition}]><!-->"), "<!--<![endif]-->", rest.trim()),
            Some((condition, rest)) => (format!("<!--[{condition}]>"), "<![endif]-->", rest.trim()),
            None => ("<!--".to_string(), "-->", rest),
        };
        if rest.is_empty() {
            self.text(&open);
            if self.children {
                self.space();
            }
            let space = Space { after: true, ..Space::default() };
            return self.stack.push(Frame { indent, close: Close::Text(close.to_string()), capture: Capture::None, ruby_block: false, space });
        }
        self.text(&format!("{open} "));
        self.written((rest, at + line.len() - rest.len()), false);
        self.text(&format!(" {close}"));
        self.space();
    }

    /// `= expr` / `~ expr` / `!= expr` — buffer-output an expression,
    /// opening an output block when it ends in `do`/`{`.
    pub(crate) fn output(&mut self, expr: &str, raw: bool, indent: usize, e_start: usize) {
        if !is_block_expr(without_comment(expr)) {
            return self.expression(expr, raw, (e_start, e_start + expr.len()));
        }
        self.out.push_str("_buf = _buf + (");
        let c_start = self.out.len();
        self.out.push_str(expr);
        self.seg(c_start, e_start, e_start + expr.len());
        // `= form_with … do |f|` — same structural shape ERB produces
        // (`(EXPR do …  end).to_s`), so the view lowerer's block-yielder
        // handling treats it identically. Closes on dedent.
        self.out.push('\n');
        self.stack.push(Frame { indent, close: Close::OutputEnd, capture: Capture::None, ruby_block: false, space: Space::default() });
    }

    /// `- code` — passthrough Ruby. Opens a `end`-closed frame when it
    /// starts a block; middle markers (`else`/…) emit inline and continue
    /// the frame `close_to` kept open.
    pub(crate) fn silent(&mut self, code: &str, indent: usize, e_start: usize) {
        self.code(code, e_start);
        if is_middle_marker(code) {
            return;
        }
        if opens_passthrough_block(code) {
            self.stack.push(Frame {
                indent,
                close: Close::RubyEnd,
                capture: Capture::None,
                ruby_block: true,
                space: Space { branches: code.trim_start().starts_with("if "), ..Space::default() },
            });
        }
    }

    /// `:name` over `body`, whose lines keep what they are indented beyond `flat`.
    fn filter(&mut self, name: &str, body: &[(usize, &str)], flat: usize) {
        let lines = body.iter().map(|(start, line)| {
            let cut = leading_ws_len(line).min(flat);
            (start + cut, &line[cut..])
        });
        if name == "ruby" {
            return lines.for_each(|(at, line)| self.code(line, at));
        }
        let at = body.first().map_or(0, |(start, _)| *start);
        let end = body.last().map_or(at, |(start, line)| start + line.len());
        let text = lines.map(|(_, line)| line).collect::<Vec<_>>().join("\n");
        let text = text.trim_end();
        let within = |open: &str, close: &str| {
            let lines: Vec<String> = text.split('\n').map(|l| format!("  {l}")).collect();
            format!("{open}\n{}\n{close}", lines.join("\n"))
        };
        match name {
            "javascript" => self.written_over(&within("<script>", "</script>"), (at, end)),
            "css" => self.written_over(&within("<style>", "</style>"), (at, end)),
            "plain" if matches!(interpolations(text).as_slice(), [((_, plain), None)] if plain == text) => self.plain(text, (at, end)),
            "plain" => self.written_over(&format!("{text}\n"), (at, end)),
            "cdata" => {
                let text = text.replace('\n', "\n    ");
                self.written_over(&format!("<![CDATA[\n    {text}\n]]>"), (at, end))
            }
            "escaped" => {
                for (before, read) in interpolations(text) {
                    let text = before.1.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;");
                    if !text.is_empty() {
                        self.plain(&text, (at, end));
                    }
                    // Not the value itself: haml escapes the whole text, what is `html_safe` in it too.
                    if let Some((_, read)) = read.filter(|(_, read)| !read.trim().is_empty()) {
                        self.expression(&format!("\"#{{{read}}}\""), false, (at, end));
                    }
                }
            }
            _ => unsupported(format!("haml filter not supported: :{name}")),
        }
        self.space();
    }

    /// `text` whose lines were moved, so that all of it is mapped to where the filter stands.
    fn written_over(&mut self, text: &str, (at, end): (usize, usize)) {
        for (before, read) in interpolations(text) {
            if !before.1.is_empty() {
                self.plain(&before.1, (at, end));
            }
            if let Some((_, read)) = read.filter(|(_, read)| !read.trim().is_empty()) {
                self.expression(read, true, (at, end));
            }
        }
    }

    pub(crate) fn html_comment(&mut self, rest: &str, indent: usize) {
        self.text("<!--");
        if !rest.is_empty() {
            self.text(&format!(" {rest}"));
        }
        self.stack.push(Frame {
            indent,
            close: Close::Text(" -->".to_string()),
            capture: Capture::None,
            ruby_block: false,
            space: Space::default(),
        });
    }

    /// `%tag.class#id{attrs}/ content` and `.class`/`#id` implicit divs.
    fn element(&mut self, content: &str, indent: usize, e_base: usize) {
        let mut head = parse_element_head(content);
        for (name, value) in std::mem::take(&mut head.html) {
            head.take_html(&name, value);
        }
        let tag = head.tag;
        if head.outer {
            self.strip();
        }

        // Open tag: static text when there's no `{…}` hash, else route the
        // merged attributes through the runtime `haml_attrs` helper.
        match &head.attrs {
            None => {
                let mut open = format!("<{tag}");
                if !head.classes.is_empty() {
                    open.push_str(&format!(" class=\"{}\"", head.classes.join(" ")));
                }
                if let Some(id) = &head.id {
                    open.push_str(&format!(" id=\"{id}\""));
                }
                open.push('>');
                self.text(&open);
            }
            Some(body) => {
                self.text(&format!("<{tag}"));
                if !parses(body) {
                    return unsupported("haml attributes that don't parse");
                }
                let given_whole = hashes(body);
                let mut body = body.clone();
                let mut before = String::new();
                let mut as_written = false;
                let class = (!head.classes.is_empty()).then(|| format!("{:?}", head.classes.join(" ")));
                let id = head.id.as_ref().map(|id| format!("{id:?}"));
                for (name, merge, given) in [("class", "haml_class", class.into_iter().chain(head.class_read.take())), ("id", "haml_id", id.into_iter().chain(head.id_read.take()))] {
                    let mut values: Vec<String> = given.collect();
                    let range = if given_whole.is_none() { find_top_level_pair(&body, name) } else { None };
                    if let Some((start, end)) = range {
                        match list_elements(&body[start..end]) {
                            Some(elements) => values.extend(elements),
                            // `id:` alone reads the local of its name, where the Hash has it.
                            None if start == end => {
                                as_written = true;
                                values.push(name.to_string());
                            }
                            None if values.is_empty() => continue,
                            None => values.push(body[start..end].to_string()),
                        }
                    }
                    let merged = match values.split_first() {
                        None if range.is_none() => continue,
                        None => "\"\"".to_string(),
                        // A literal here is a shortcut's.
                        Some((first, rest)) => {
                            let alone = rest.is_empty() && range.is_none_or(|(start, end)| start == end);
                            let first = if alone || first.starts_with('"') && !first.contains('#') { first.clone() } else { format!("{merge}(\"\", {first})") };
                            rest.iter().fold(first, |merged, value| format!("{merge}({merged}, {value})"))
                        }
                    };
                    match range {
                        Some((start, end)) => body = splice(&body, (start, end), &format!("{}{merged}", if start == end { " " } else { "" })),
                        None => before.push_str(&format!("{name}: {merged}, ")),
                    }
                }
                let mut parts = match given_whole {
                    None => {
                        let pairs = format!("{before}{body}").trim_end().trim_end_matches(',').to_string();
                        vec![format!("{{ {} }}", Some(&pairs).filter(|_| !as_written).and_then(|p| sorted_pairs(p, false)).unwrap_or(pairs))]
                    }
                    Some(given) if before.is_empty() => given,
                    Some(given) => std::iter::once(format!("{{ {} }}", before.trim_end().trim_end_matches(','))).chain(given).collect(),
                };
                parts.extend(head.object.take().map(|object| format!("haml_object({object})")));
                let hash_expr = parts.into_iter().reduce(|merged, part| format!("haml_merge({merged}, {part})")).unwrap_or_default();
                self.out.push_str("_buf = _buf + (haml_attrs(");
                let c_start = self.out.len();
                self.out.push_str(&hash_expr);
                // Map the attribute code back to the `{…}` body's range.
                self.seg(c_start, head.attrs_range.0 + e_base, head.attrs_range.1 + e_base);
                self.out.push_str(")).to_s\n");
                self.text(">");
            }
        }

        let (value, off) = (head.value.as_str(), e_base + head.value_at);
        if head.self_close && !value.is_empty() {
            unsupported("haml self-closing tag with content");
        }
        if head.self_close || value.is_empty() && !self.children && VOID_ELEMENTS.contains(&tag.as_str()) {
            if !head.outer {
                self.space();
            }
            return;
        }

        let raw = head.action == Some(b'!');
        let (output, inner) = match head.action {
            Some(b'&' | b'!') => match value.strip_prefix(['=', '~']) {
                Some(inner) => (true, inner),
                None => (false, value),
            },
            Some(_) => (true, value),
            None => (false, value),
        };
        let (output, inner) = match inner.strip_prefix('=') {
            Some(text) if output => (false, text),
            _ => (output, inner),
        };
        let off = off + (value.len() - inner.len()) + leading_ws_len(inner);
        let inner = inner.trim();
        if value.is_empty() {
            // Block element — children render, dedent emits `</tag>`.
            let tight = head.inner || matches!(tag.as_str(), "textarea" | "pre" | "code");
            if self.children && !tight {
                self.space();
            }
            let space = Space { tight, after: !head.outer, ..Space::default() };
            return self.stack.push(Frame { indent, close: Close::Tag(tag), capture: Capture::None, ruby_block: false, space });
        }
        match output {
            true => self.expression(inner, raw, (off, off + inner.len())),
            false => self.written((inner, off), raw),
        }
        self.text(&format!("</{tag}>"));
        if !head.outer {
            self.space();
        }
    }
}

/// `if IE] text`: what the bracket opened before it holds, and the text.
fn condition(rest: &str) -> Option<(&str, &str)> {
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '[') - i32::from(c == ']');
        depth == 0
    })?;
    Some((&rest[..end], &rest[end + 1..]))
}

/// Text cut at its `#{…}`, `#@x` and `#$x`: what stands before each, a backslash that escapes one gone, and what it reads,
/// both with where they start.
#[allow(clippy::type_complexity)]
fn interpolations(text: &str) -> Vec<((usize, String), Option<(usize, &str)>)> {
    let mut out = Vec::new();
    let (mut from, mut plain, mut at) = (0, String::new(), 0);
    while let Some(ch) = text[at..].chars().next() {
        let rest = &text[at..];
        let slashes = rest.bytes().take_while(|b| *b == b'\\').count();
        let opens = rest[slashes..].starts_with("#{") || rest[slashes..].starts_with("#@") || rest[slashes..].starts_with("#$");
        if !opens {
            let len = slashes.max(ch.len_utf8());
            plain.push_str(&rest[..len]);
            at += len;
            continue;
        }
        plain.push_str(&rest[..slashes / 2]);
        let hash = &rest[slashes..];
        let read = if hash.starts_with("#{") {
            interpolation_end(hash).map(|end| (2, end - 1, end))
        } else {
            let sigils = 1 + hash[1..].bytes().take_while(|b| matches!(b, b'@' | b'$')).count();
            let name = hash[sigils..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(hash.len() - sigils);
            (name > 0).then_some((1, sigils + name, sigils + name))
        };
        let Some((start, end, len)) = read.filter(|_| slashes % 2 == 0) else {
            plain.push('#');
            at += slashes + 1;
            continue;
        };
        out.push(((from, std::mem::take(&mut plain)), Some((at + slashes + start, &hash[start..end]))));
        at += slashes + len;
        from = at;
    }
    out.push(((from, plain), None));
    out
}

/// `text` as it stands, a `#{` in it among the rest.
fn plain_literal(text: &str) -> String {
    ruby_string_literal(&text.replace("#{", "#\0{").replace("#@", "#\0@").replace("#$", "#\0$")).replace("#\0", "\\#")
}

/// One of the arguments a `{…}` hands haml.
struct Group {
    range: (usize, usize),
    /// A pair's, or a `**given`'s, which has neither.
    pair: Option<(Option<PairKey>, Option<(usize, usize)>)>,
}

struct PairKey {
    name: String,
    value_is_hash: bool,
}

/// In a loop of a method that takes everything, where a template may `yield`, `next` and pass a bare `**` on.
fn parses(body: &str) -> bool {
    ruby_prism::parse(format!("def _(*, **, &)\nwhile _\n_({body}\n)\nend\nend").as_bytes()).errors().next().is_none()
}

/// `body` read as the arguments of a call, which is what haml makes of it.
fn groups(body: &str) -> Vec<Group> {
    let source = format!("_({body}\n)");
    let result = ruby_prism::parse(source.as_bytes());
    let range = |l: ruby_prism::Location<'_>| (l.start_offset() - 2, l.end_offset() - 2);
    let program = result.node();
    let statement = program.as_program_node().and_then(|p| p.statements().body().iter().next());
    let Some(arguments) = statement.and_then(|s| s.as_call_node()).and_then(|c| c.arguments()) else { return Vec::new() };
    let mut out = Vec::new();
    for argument in arguments.arguments().iter() {
        let Some(pairs) = argument.as_keyword_hash_node() else {
            out.push(Group { range: range(argument.location()), pair: None });
            continue;
        };
        for element in pairs.elements().iter() {
            let whole = range(element.location());
            let pair = element.as_assoc_node().map(|pair| {
                let key = pair.key();
                let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
                let name = key.as_symbol_node().map(|k| text(k.unescaped())).or_else(|| key.as_string_node().map(|k| text(k.unescaped())));
                let value = pair.value();
                // `id:` alone.
                let at = if value.as_implicit_node().is_some() { (whole.1, whole.1) } else { range(value.location()) };
                (name.map(|name| PairKey { name, value_is_hash: value.as_hash_node().is_some() }), Some(at))
            });
            out.push(Group { range: whole, pair: Some(pair.unwrap_or((None, None))) });
        }
    }
    out
}

/// The Hashes a `{…}` or `(…)` holds where one of them isn't written out (`@given, title: "t"`), else `None`.
fn hashes(body: &str) -> Option<Vec<String>> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for Group { range, pair } in groups(body) {
        let group = &body[range.0..range.1];
        match out.last_mut() {
            Some((true, pairs)) if pair.is_some() => pairs.push_str(&format!(", {group}")),
            _ => out.push((pair.is_some(), group.to_string())),
        }
    }
    let given = out.iter().any(|(pair, _)| !pair);
    given.then(|| out.into_iter().map(|(pair, group)| if pair { format!("{{ {group} }}") } else { group }).collect())
}

/// Where the value of the pair of `name` is, however its key is written.
fn find_top_level_pair(body: &str, name: &str) -> Option<(usize, usize)> {
    groups(body).into_iter().find_map(|group| match group.pair {
        Some((Some(key), value)) if key.name == name => value,
        _ => None,
    })
}

/// The pairs in the order Haml writes and evaluates them, by name, a literal `data:` / `aria:` Hash's too. `None` where
/// they are so already, or a key is not known here (`**opts`, `key => 1`), which Haml sorts as it renders.
fn sorted_pairs(body: &str, nested: bool) -> Option<String> {
    let mut pairs = Vec::new();
    let mut reordered = false;
    let (mut effects, mut reads, mut assigns) = (0, false, false);
    for Group { range, pair } in groups(body) {
        let (key, value_at) = pair.and_then(|(key, value)| key.zip(value))?;
        // Not dasherized at the top level, where Haml writes the name as given.
        let name = if nested { key.name.replace('_', "-") } else { key.name };
        let value = &body[value_at.0..value_at.1];
        // Haml leaves a Hash with a bare `a:` in it to run time, in its source order.
        if value.is_empty() {
            return None;
        }
        effects += usize::from(!is_plain_read(value));
        reads |= value.starts_with(|c: char| c == '@' || c.is_alphabetic() || c == '_') && !matches!(value, "true" | "false" | "nil");
        assigns |= value.contains('=') || value.contains("<<");
        let inner = (matches!(name.as_str(), "data" | "aria") && !nested && key.value_is_hash)
            .then(|| sorted_pairs(&value[1..value.len() - 1], true))
            .flatten();
        reordered |= inner.is_some();
        let text = inner.map_or_else(|| body[range.0..range.1].to_string(), |inner| format!("{}{{ {inner} }}", &body[range.0..value_at.0]));
        pairs.push((name, text));
    }
    // Not a nested Hash whose values may act on one another: Haml evaluates that one as written, and sorts what it renders.
    if nested && (effects > 1 || (assigns && reads)) {
        return None;
    }
    reordered |= !pairs.is_sorted_by(|a, b| a.0 <= b.0);
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    reordered.then(|| pairs.into_iter().map(|(_, text)| text).collect::<Vec<_>>().join(", "))
}

/// A literal with no interpolation, or a local, ivar or constant.
fn is_plain_read(value: &str) -> bool {
    if value.starts_with(['"', '\'']) {
        return !value.contains("#{");
    }
    let name = value.strip_prefix(':').or_else(|| value.strip_prefix('@')).unwrap_or(value);
    name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The elements of a list written out, each of which Haml leaves out where it doesn't hold. `None` where they aren't known here.
fn list_elements(value: &str) -> Option<Vec<String>> {
    let result = ruby_prism::parse(value.as_bytes());
    let program = result.node();
    let statements = program.as_program_node()?.statements();
    let mut body = statements.body().iter();
    let list = body.next().filter(|_| body.next().is_none())?;
    let list = list.as_array_node()?;
    let bracketed = list.opening_loc()?.as_slice() == b"[";
    let element = |node: ruby_prism::Node<'_>| {
        if bracketed {
            return node.as_splat_node().is_none().then(|| value[node.location().start_offset()..node.location().end_offset()].to_string());
        }
        let word = node.as_string_node().map(|w| w.unescaped().to_vec()).or_else(|| node.as_symbol_node().map(|w| w.unescaped().to_vec()))?;
        Some(plain_literal(&String::from_utf8(word).ok()?))
    };
    list.elements().iter().map(element).collect()
}

fn is_list(code: &str) -> bool {
    let result = ruby_prism::parse(code.as_bytes());
    let program = result.node();
    result.errors().next().is_none() && program.as_program_node().and_then(|p| p.statements().body().iter().next()).is_some_and(|s| s.as_array_node().is_some())
}

/// Replace `body[range.0..range.1]` with `replacement`.
fn splice(body: &str, range: (usize, usize), replacement: &str) -> String {
    format!("{}{}{}", &body[..range.0], replacement, &body[range.1..])
}

/// Does this line's content carry a Ruby tail that a trailing comma could
/// continue onto the next line? True for output/silent lines and for
/// elements with inline `=` output; false for plain text (so `%p Hello,`
/// is not mis-joined).
fn ruby_tail_can_continue(content: &str) -> bool {
    match content.as_bytes() {
        [b'=', b'=', ..] | [b'-', b'#', ..] | [b'&' | b'!', b'=', b'=', ..] => false,
        [b'=' | b'~' | b'-', ..] | [b'&' | b'!', b'=' | b'~', ..] => true,
        _ if is_element(content) => {
            let head = parse_element_head(content);
            match head.action {
                Some(b'=' | b'~') => !head.value.starts_with('='),
                Some(b'&' | b'!') => head.value.starts_with(['=', '~']) && !head.value.starts_with("=="),
                _ => false,
            }
        }
        _ => false,
    }
}

#[derive(Default)]
struct ElementHead {
    tag: String,
    classes: Vec<String>,
    id: Option<String>,
    /// `(class=@read)` and `(id=@read)`.
    class_read: Option<String>,
    /// `[@loan, :prefix]`.
    object: Option<String>,
    id_read: Option<String>,
    /// The `{…}` attribute-hash body (without braces), if present.
    attrs: Option<String>,
    /// Byte range of `attrs` within the *line content* (for span mapping).
    attrs_range: (usize, usize),
    /// The `(name="value")` attributes, each value as Ruby.
    html: Vec<(String, String)>,
    /// `>` and `<`.
    outer: bool,
    inner: bool,
    self_close: bool,
    /// `=`, `~`, `&` or `!` before the value.
    action: Option<u8>,
    value: String,
    value_at: usize,
    /// The attributes go on in the next line, joined by this.
    open: Option<char>,
}

impl ElementHead {
    /// An attribute of `(…)`: the `{…}` beside it goes before it, but for a class or an id, which are put together.
    fn take_html(&mut self, name: &str, value: String) {
        let literal = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).filter(|v| !v.contains(['#', '\\']));
        let body = self.attrs.get_or_insert_default();
        match (name, literal) {
            ("class", Some(classes)) if !classes.trim().is_empty() => return self.classes.extend(classes.split_whitespace().map(str::to_string)),
            ("id", Some(id)) => return self.id = Some(self.id.iter().map(String::as_str).chain([id]).collect::<Vec<_>>().join("_")),
            ("class", _) => return self.class_read = Some(value),
            ("id", None) => return self.id_read = Some(value),
            ("data" | "aria", _) if find_top_level_pair(body, name).is_some() => return *body = format!("{{ {name}: {value} }}, {body}"),
            _ if find_top_level_pair(body, name).is_some() => return,
            _ => {}
        }
        // Not a bare pair before a Hash read whole, which Ruby takes after no keyword.
        *body = match groups(body).first() {
            Some(first) if first.pair.is_none() => format!("{{ {name:?}: {value} }}, {body}"),
            _ => format!("{name:?}: {value}{}{body}", if body.is_empty() { "" } else { ", " }),
        };
    }
}

/// Parse the `%tag.class#id{attrs}/` head of an element line.
fn parse_element_head(content: &str) -> ElementHead {
    let bytes = content.as_bytes();
    let run = |from: usize, of: fn(u8) -> bool| from + bytes[from..].iter().take_while(|b| of(**b)).count();
    let mut head = ElementHead::default();
    let mut pos = 0;
    if bytes[0] == b'%' {
        pos = run(1, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'));
        head.tag = content[1..pos].to_string();
    }
    if head.tag.is_empty() {
        head.tag.push_str("div");
    }
    while let Some(kind @ (b'.' | b'#')) = bytes.get(pos) {
        let end = run(pos + 1, is_class_char);
        let name = content[pos + 1..end].to_string();
        if name.is_empty() {
            unsupported("haml element with an empty class or id");
        } else if *kind == b'.' {
            head.classes.push(name);
        } else {
            head.id = Some(name);
        }
        pos = end;
    }

    let (mut hash, mut html, mut object) = (false, false, false);
    loop {
        match bytes.get(pos) {
            Some(b'{') if !hash => {
                hash = true;
                // The scanner reads an interpolation, so it is given one.
                let Some(end) = interpolation_end(&format!("#{}", &content[pos..])) else {
                    head.open = Some('\n');
                    return head;
                };
                let end = pos + end - 1;
                head.attrs_range = (pos + 1, end - 1);
                head.attrs = Some(content[pos + 1..end - 1].trim().to_string());
                pos = end;
            }
            Some(b'(') if !html => {
                html = true;
                match html_attributes(&content[pos + 1..]) {
                    Some((attributes, len)) => {
                        head.html = attributes;
                        pos += 1 + len;
                    }
                    None => {
                        head.open = Some(' ');
                        return head;
                    }
                }
            }
            Some(b'[') if !object => {
                object = true;
                let end = content[pos..].match_indices(']').map(|(n, _)| pos + n + 1).find(|end| is_list(&content[pos..*end]));
                let Some(end) = end else {
                    unsupported("haml object reference that doesn't close");
                    break;
                };
                head.object = Some(content[pos + 1..end - 1].to_string());
                head.attrs.get_or_insert_default();
                pos = end;
            }
            _ => break,
        }
    }

    let marks = ["<>", "><", ">", "<"].into_iter().find(|m| content[pos..].starts_with(m)).unwrap_or_default();
    (head.outer, head.inner) = (marks.contains('>'), marks.contains('<'));
    pos += marks.len();
    match bytes.get(pos) {
        Some(b'/') => head.self_close = true,
        Some(action @ (b'=' | b'~' | b'&' | b'!')) => head.action = Some(*action),
        _ => pos = pos.wrapping_sub(1),
    }
    pos = pos.wrapping_add(1);
    head.value_at = pos + leading_ws_len(&content[pos..]);
    head.value = content[pos..].trim().to_string();
    head
}

/// `name="value" other=@read flag)`, and its length. `None` where it doesn't close in this text.
fn html_attributes(text: &str) -> Option<(Vec<(String, String)>, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        at += leading_ws_len(&text[at..]);
        let rest = &text[at..];
        if rest.starts_with(')') {
            return Some((out, at + 1));
        }
        let name = rest.find(|c: char| !(c.is_alphanumeric() || "-:@#_.".contains(c))).filter(|n| *n > 0);
        let Some(name) = name else {
            if !rest.is_empty() {
                unsupported("haml `(…)` attributes that don't parse");
                return Some((out, text.len()));
            }
            return None;
        };
        let (name, after) = (&rest[..name], rest[name..].trim_start());
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            out.push((name.to_string(), "true".to_string()));
            at = text.len() - after.len();
            continue;
        };
        let (value, len) = match value.chars().next()? {
            quote @ ('"' | '\'') => {
                let len = quoted_len(&value[1..], quote)?;
                (ruby_string_literal(&value[1..1 + len]), len + 2)
            }
            _ => {
                let len = value.find(|c: char| !(c.is_alphanumeric() || "@$_".contains(c))).unwrap_or(value.len());
                (value[..len].to_string(), len)
            }
        };
        out.push((name.to_string(), value));
        at = text.len() - (after[after.find('=').map_or(0, |n| n + 1)..].trim_start().len() - len);
    }
}

/// How long the text is before `quote`, the quotes inside a `#{…}` aside.
fn quoted_len(text: &str, quote: char) -> Option<usize> {
    let mut at = 0;
    while let Some(ch) = text[at..].chars().next() {
        if ch == quote {
            return Some(at);
        }
        if ch == '\\' {
            unsupported("haml `(…)` attribute with a backslash");
        }
        at += text[at..].starts_with("#{").then(|| interpolation_end(&text[at..])).flatten().unwrap_or(ch.len_utf8());
    }
    None
}

fn is_class_char(b: u8) -> bool {
    is_name_char(b) || matches!(b, b':' | b'@')
}

pub(crate) fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Split into `(byte_offset, line_without_newline)` pairs.
pub(crate) fn split_lines(source: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            out.push((start, &source[start..i]));
            start = i + 1;
        }
    }
    if start < source.len() {
        out.push((start, &source[start..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_tag_and_class_shortcut() {
        let (ruby, _) = compile_haml_mapped("%p hello\n.box\n");
        assert!(ruby.contains("_buf = _buf + \"<p>\""), "got:\n{ruby}");
        assert!(ruby.contains("_buf = _buf + \"hello\""));
        assert!(ruby.contains("_buf = _buf + \"</p>\""));
        assert!(ruby.contains("_buf = _buf + \"<div class=\\\"box\\\">\""));
        assert!(ruby.contains("_buf = _buf + \"</div>\""));
    }

    #[test]
    fn inline_output_and_id() {
        let (ruby, _) = compile_haml_mapped("%h1#title= @post.name\n");
        assert!(ruby.contains("<h1 id=\\\"title\\\">"), "got:\n{ruby}");
        assert!(ruby.contains("_buf = _buf + (@post.name\n).to_s"), "got:\n{ruby}");
        assert!(ruby.contains("</h1>"));
    }

    #[test]
    fn silent_block_closes_with_end() {
        let (ruby, _) = compile_haml_mapped("- if x\n  %p yes\n");
        assert!(ruby.contains("if x\n"), "got:\n{ruby}");
        assert!(ruby.contains("<p>"));
        assert!(ruby.trim_end().contains("end\n"), "block must close: {ruby}");
    }

    #[test]
    fn if_else_middle_marker_keeps_block_open() {
        let (ruby, _) = compile_haml_mapped("- if x\n  a\n- else\n  b\n");
        // exactly one `end`, with `else` continuing the block.
        assert_eq!(ruby.matches("\nend\n").count(), 1, "got:\n{ruby}");
        assert!(ruby.contains("else\n"), "got:\n{ruby}");
    }

    #[test]
    fn output_do_block_closes_with_end_to_s() {
        let (ruby, _) = compile_haml_mapped("= form_with model: @p do |f|\n  %p inner\n");
        assert!(ruby.contains("_buf = _buf + (form_with model: @p do |f|"), "got:\n{ruby}");
        assert!(ruby.contains("end).to_s"), "got:\n{ruby}");
    }

    #[test]
    fn attribute_hash_via_haml_attrs() {
        let (ruby, _) = compile_haml_mapped("%a{href: url, data: { id: x }} link\n");
        assert!(ruby.contains("haml_attrs({ data: { id: x }, href: url })"), "got:\n{ruby}");
        assert!(ruby.contains("_buf = _buf + \"<a\""));
    }

    #[test]
    fn class_shortcut_folds_into_attr_hash() {
        let (ruby, _) = compile_haml_mapped("%span.flag{title: t}\n");
        assert!(ruby.contains("haml_attrs({ class: \"flag\", title: t })"), "got:\n{ruby}");
    }

    #[test]
    fn class_shortcut_merges_a_scalar_hash_class_via_haml_class() {
        let (ruby, _) = compile_haml_mapped(".gadget{ class: @key }\n");
        assert!(
            ruby.contains("haml_attrs({ class: haml_class(\"gadget\", @key) })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn class_shortcut_merges_a_conditional_hash_class() {
        let (ruby, _) = compile_haml_mapped(".gadget{ class: @flag ? 'on' : 'off' }\n");
        assert!(
            ruby.contains("haml_attrs({ class: haml_class(\"gadget\", @flag ? 'on' : 'off') })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn class_shortcut_chains_an_array_literal_hash_class() {
        let (ruby, _) =
            compile_haml_mapped(".gadget{ class: [@flag && 'hot', @other && 'cold'] }\n");
        assert!(
            ruby.contains(
                "haml_attrs({ class: haml_class(haml_class(\"gadget\", @flag && 'hot'), @other && 'cold') })"
            ),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn class_shortcut_merges_a_hash_rocket_symbol_class_key() {
        // The key spelling is left alone — only the VALUE is rewritten.
        let (ruby, _) = compile_haml_mapped(".gadget{ :class => @key }\n");
        assert!(
            ruby.contains("haml_attrs({ :class => haml_class(\"gadget\", @key) })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn class_shortcut_merges_a_hash_rocket_string_class_key() {
        let (ruby, _) = compile_haml_mapped(".gadget{ 'class' => @key }\n");
        assert!(
            ruby.contains("haml_attrs({ 'class' => haml_class(\"gadget\", @key) })"),
            "got:\n{ruby}"
        );
        let (ruby, _) = compile_haml_mapped(".gadget{ \"class\" => @key }\n");
        assert!(
            ruby.contains("haml_attrs({ \"class\" => haml_class(\"gadget\", @key) })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn subclass_key_is_not_mistaken_for_class() {
        // `subclass:` must not be detected as the `class:` merge key —
        // the shortcut folds as it does with no hash `class:` at all.
        let (ruby, _) = compile_haml_mapped(".gadget{ subclass: @key }\n");
        assert!(
            ruby.contains("haml_attrs({ class: \"gadget\", subclass: @key })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn nested_data_class_is_not_mistaken_for_top_level_class() {
        // `data: { class: … }`'s `class:` sits inside `data`'s nested
        // hash (depth > 0) — not the top-level `class:` merge key.
        let (ruby, _) = compile_haml_mapped(".gadget{ data: { class: 'x' } }\n");
        assert!(
            ruby.contains("haml_attrs({ class: \"gadget\", data: { class: 'x' } })"),
            "got:\n{ruby}"
        );
    }

    #[test]
    fn a_list_goes_to_haml_class_whole_or_by_its_words() {
        for (page, writes) in [
            (".gadget{ class: [*@tags] }", "class: haml_class(\"gadget\", [*@tags])"),
            (".gadget{ class: %w[a b] }", "class: haml_class(haml_class(\"gadget\", \"a\"), \"b\")"),
            ("%p{ class: [@k, 'b'] }", "class: haml_class(haml_class(\"\", @k), 'b')"),
            ("%p{ class: @k }", "class: @k"),
            ("%a.c(class=@l){ class: @k }", "class: haml_class(haml_class(\"c\", @l), @k)"),
            ("#a.c{ @given }", "haml_merge({ class: \"c\", id: \"a\" }, @given)"),
            ("%a{ @given, title: 't', lang: 'a' }", "haml_attrs(haml_merge(@given, { title: 't', lang: 'a' }))"),
            ("%a{ @given }(title=\"t\")", "haml_attrs(haml_merge({ \"title\": \"t\" }, @given))"),
            ("%a{ @on ? @given : @other }", "haml_attrs(@on ? @given : @other)"),
            ("%li.a[@loans[0], 'x']", "haml_attrs(haml_merge({ class: \"a\" }, haml_object(@loans[0], 'x')))"),
        ] {
            let (ruby, _) = compile_haml_mapped(page);
            assert!(ruby.contains(writes), "{page}:\n{ruby}");
        }
    }

    #[test]
    fn attributes_ruby_cannot_read_are_reported() {
        for page in ["%p{ class: [ }", "%p{ class: [1 }", "%p{ a: 1 b: 2 }"] {
            let ((ruby, _), gaps) = crate::ingest::survey::gaps_of(|| compile_haml_mapped(page));
            assert!(!ruby.contains("haml_attrs"), "{page}:\n{ruby}");
            assert!(gaps.iter().any(|gap| gap.to_string().contains("haml attributes that don't parse")), "{page}: {gaps:?}");
        }
        for page in ["%p{ title: (next if @last), b: @b }", "%p{ class: yield }", "%p{ **given, a: 1 }", "%p{ a:, b: 1 }"] {
            assert!(compile_haml_mapped(page).0.contains("haml_attrs"), "{page}");
        }
    }

    #[test]
    fn void_and_self_close_have_no_close_tag() {
        let (ruby, _) = compile_haml_mapped("%hr.spacer/\n%br\n%meta{name: x}\n");
        assert!(!ruby.contains("</hr>"), "got:\n{ruby}");
        assert!(!ruby.contains("</br>"));
        assert!(!ruby.contains("</meta>"));
    }

    #[test]
    fn ruby_filter_emits_body_as_code() {
        let (ruby, _) = compile_haml_mapped(":ruby\n  primary.item :x, y\n");
        assert!(ruby.contains("primary.item :x, y\n"), "got:\n{ruby}");
        assert!(!ruby.contains("\"primary"), "filter body must be code, not text: {ruby}");
    }

    #[test]
    fn comment_is_dropped() {
        let (ruby, _) = compile_haml_mapped("-# hidden\n%p shown\n");
        assert!(!ruby.contains("hidden"), "got:\n{ruby}");
        assert!(ruby.contains("<p>"));
    }

    #[test]
    fn nesting_closes_on_dedent() {
        let (ruby, _) = compile_haml_mapped(".outer\n  .inner\n    = x\n");
        // Both divs open and both close, in order.
        let opens = ruby.matches("<div class=").count();
        let closes = ruby.matches("</div>").count();
        assert_eq!(opens, 2, "got:\n{ruby}");
        assert_eq!(closes, 2, "got:\n{ruby}");
    }

    // --- regressions found against real Mastodon HAML ---

    #[test]
    fn hash_interpolation_line_is_text_not_id() {
        // `#{expr}` at line start is interpolated text, not an `#id` div.
        let (ruby, _) = compile_haml_mapped("#{n + 1}.\n");
        assert!(ruby.contains("_buf = _buf + (n + 1\n).to_s\n_buf = _buf + \".\""), "got:\n{ruby}");
        assert!(!ruby.contains("id="), "got:\n{ruby}");
    }

    #[test]
    fn trailing_ruby_comment_does_not_break_closer() {
        let (ruby, _) = compile_haml_mapped("= f.hidden_field :id if x # note\n");
        assert!(ruby.contains("# note\n).to_s"), "got:\n{ruby}");
    }

    #[test]
    fn bare_hash_expression_attrs_pass_through() {
        // `%tag{ a_hash_method }` — the body is the hash itself, not pairs.
        let (ruby, _) = compile_haml_mapped("%html{ html_attributes }\n");
        assert!(ruby.contains("haml_attrs(html_attributes)"), "got:\n{ruby}");
    }

    #[test]
    fn inline_output_multiline_continuation_joins() {
        let (ruby, _) = compile_haml_mapped("%p= t key,\n  foo: 1\n");
        assert!(ruby.contains("t key, foo: 1"), "got:\n{ruby}");
    }

    #[test]
    fn program_has_buf_prologue_and_epilogue() {
        let (ruby, _) = compile_haml_mapped("%p hi\n");
        assert!(ruby.starts_with("_buf = \"\"\n"));
        assert_eq!(ruby.trim_end().lines().last(), Some("_buf"));
    }

    /// Compiled before without a word, the first as `<li>[@loan] x</li>`.
    #[test]
    fn a_form_not_compiled_is_recorded() {
        for (page, says) in [
            (".w-1/2 y", "haml self-closing tag with content"),
            ("%p.é x", "haml element with an empty class or id"),
            (":markdown\n  x", "haml filter not supported: :markdown"),
            ("%a(title=\"a\\\"b\") x", "haml `(…)` attribute with a backslash"),
            ("%a(+) x", "haml `(…)` attributes that don't parse"),
            ("%p{ title: \"ok\"", "haml attributes that don't close"),
        ] {
            let ((ruby, _), gaps) = crate::ingest::survey::gaps_of(|| compile_haml_mapped(page));
            assert!(gaps.iter().any(|gap| gap.to_string().contains(says)), "{page}: {gaps:?}\n{ruby}");
        }
        let (_, gaps) = crate::ingest::survey::gaps_of(|| compile_haml_mapped("%a(title=\"t\"\n  lang=@l){ id: \"i\",\n  class: \"k\" }= @n\n"));
        assert!(gaps.is_empty(), "{gaps:?}");
    }
}
