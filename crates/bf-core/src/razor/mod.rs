//! Razor components (`.razor`) read for the Razor preview: the markup as a tree with source offsets, the
//! C# parts set aside. Control flow (`@if`, `@foreach`, …) becomes a labeled block holding the markup of
//! its body; expressions stay expressions until the preview evaluates them against what it knows (the
//! literal values of fields in `@code`, the parameters a parent passed).
//!
//! [`css`] parses stylesheets (the app's own Bootstrap and app.css, scoped `.razor.css`), [`dom`] expands
//! a page with its components and layout into a document and computes each element's style.

pub mod css;
pub mod dom;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

/// A parsed `.razor` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// The route of `@page "/route"`.
    pub route: Option<String>,
    /// The layout `@layout Name` names.
    pub layout: Option<String>,
    pub nodes: Vec<Node>,
    /// Literal values known from `@code` / `@functions` and `@{ }` blocks: `int count = 0;`,
    /// `string Title { get; set; } = "Hi";`.
    pub fields: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    /// Text with its character references decoded.
    Text(String),
    /// `@expr` or `@(expr)`.
    Expr { code: String, at: usize },
    /// The markup of a control block: `@if (cond)`, `else`, `@foreach (var x in xs)`, …
    Block { label: String, children: Vec<Node>, at: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// As written (components start with an upper-case letter).
    pub tag: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
    /// Offset of the `<` in the source.
    pub at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    /// None for an attribute without a value (`disabled`).
    pub value: Option<Vec<Part>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Expr(String),
}

impl Element {
    pub fn is_component(&self) -> bool {
        self.tag.starts_with(|c: char| c.is_ascii_uppercase()) || self.tag.contains('.')
    }
}

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];
const CONTROL: &[&str] = &["if", "foreach", "for", "while", "switch", "lock", "do", "try"];
const DIRECTIVES: &[&str] =
    &["using", "inject", "inherits", "attribute", "implements", "namespace", "rendermode", "typeparam", "preservewhitespace", "model", "addTagHelper", "section"];

/// Parses a `.razor` file. Never fails: what it can't make sense of becomes text.
pub fn parse(source: &str) -> Page {
    let mut p = Parser { s: source, b: source.as_bytes(), i: 0, open: Vec::new(), page: Page::default(), code: Vec::new() };
    let nodes = p.markup(End::Eof);
    p.page.nodes = nodes;
    let code = std::mem::take(&mut p.code);
    for c in &code {
        fields(c, &mut p.page.fields);
    }
    p.page
}

#[derive(Clone, Copy, PartialEq)]
enum End<'a> {
    Eof,
    Close(&'a str),
    /// A `@:` line inside code.
    Line,
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    /// Elements open around the current position (lower-case), for closing tags that skip a level.
    open: Vec<String>,
    page: Page,
    /// The C# of `@code` blocks and statements of `@{ }` blocks, read for field values afterwards.
    code: Vec<String>,
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

impl<'a> Parser<'a> {
    fn peek(&self, k: usize) -> u8 {
        self.b.get(self.i + k).copied().unwrap_or(0)
    }

    fn starts(&self, s: &str) -> bool {
        self.b[self.i.min(self.b.len())..].starts_with(s.as_bytes())
    }

    fn skip_ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    /// Moves to a char boundary at or after `i` (the scanners step over bytes).
    fn fix(&mut self) {
        while self.i < self.b.len() && !self.s.is_char_boundary(self.i) {
            self.i += 1;
        }
        self.i = self.i.min(self.b.len());
    }

    fn ident(&mut self) -> &'a str {
        let start = self.i;
        while self.i < self.b.len() && is_ident(self.b[self.i]) {
            self.i += 1;
        }
        self.fix();
        &self.s[start..self.i]
    }

    /// Skips to just after `end`, or to the end of the source.
    fn skip_past(&mut self, end: &str) {
        match self.s[self.i..].find(end) {
            Some(k) => self.i += k + end.len(),
            None => self.i = self.b.len(),
        }
    }

    /// Skips a C# string, char literal or comment at the cursor; false if there is none.
    fn skip_csharp_literal(&mut self) -> bool {
        let c = self.peek(0);
        match c {
            b'/' if self.peek(1) == b'/' => {
                self.skip_past("\n");
                true
            }
            b'/' if self.peek(1) == b'*' => {
                self.skip_past("*/");
                true
            }
            b'@' if self.peek(1) == b'"' => {
                // Verbatim string: "" is a quote.
                self.i += 2;
                while self.i < self.b.len() {
                    if self.b[self.i] == b'"' {
                        if self.peek(1) == b'"' {
                            self.i += 2;
                            continue;
                        }
                        self.i += 1;
                        break;
                    }
                    self.i += 1;
                }
                true
            }
            b'$' if self.peek(1) == b'"' || (self.peek(1) == b'@' && self.peek(2) == b'"') => {
                self.i += 1;
                self.skip_csharp_literal()
            }
            b'"' | b'\'' => {
                self.i += 1;
                while self.i < self.b.len() && self.b[self.i] != c && self.b[self.i] != b'\n' {
                    if self.b[self.i] == b'\\' {
                        self.i += 1;
                    }
                    self.i += 1;
                }
                self.i = (self.i + 1).min(self.b.len());
                true
            }
            _ => false,
        }
    }

    /// The text between balanced `open` / `close` at the cursor (which is on `open`); the cursor ends
    /// after `close`.
    fn balanced(&mut self, open: u8, close: u8) -> &'a str {
        let start = self.i + 1;
        let mut depth = 0;
        while self.i < self.b.len() {
            if self.skip_csharp_literal() {
                continue;
            }
            let c = self.b[self.i];
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    self.i += 1;
                    self.fix();
                    return &self.s[start..self.i - 1];
                }
            }
            self.i += 1;
        }
        self.fix();
        &self.s[start.min(self.s.len())..]
    }

    fn markup(&mut self, end: End) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut text = String::new();
        let flush = |text: &mut String, nodes: &mut Vec<Node>| {
            if !text.is_empty() {
                nodes.push(Node::Text(decode_entities(&std::mem::take(text))));
            }
        };
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if end == End::Line && c == b'\n' {
                self.i += 1;
                break;
            }
            if c == b'<' {
                if self.starts("<!--") {
                    self.skip_past("-->");
                    continue;
                }
                if self.peek(1) == b'/' {
                    let save = self.i;
                    self.i += 2;
                    let name = self.tag_name();
                    if let End::Close(open) = end
                        && name.eq_ignore_ascii_case(open)
                    {
                        self.skip_past(">");
                        flush(&mut text, &mut nodes);
                        return nodes;
                    }
                    if self.open.iter().any(|o| o.eq_ignore_ascii_case(name)) && !name.is_empty() {
                        // Closes an element further out: this one ends here.
                        self.i = save;
                        flush(&mut text, &mut nodes);
                        return nodes;
                    }
                    // A stray closing tag.
                    self.skip_past(">");
                    continue;
                }
                if self.peek(1) == b'!' || self.peek(1) == b'?' {
                    self.skip_past(">");
                    continue;
                }
                if is_ident_start(self.peek(1)) {
                    flush(&mut text, &mut nodes);
                    self.element(&mut nodes);
                    continue;
                }
            }
            if c == b'@' {
                let mut produced = Vec::new();
                self.at(&mut produced, &mut text);
                if !produced.is_empty() {
                    flush(&mut text, &mut nodes);
                    nodes.append(&mut produced);
                }
                continue;
            }
            // Plain text up to the next interesting byte.
            let start = self.i;
            self.i += 1;
            while self.i < self.b.len() && !matches!(self.b[self.i], b'<' | b'@' | b'\n') {
                self.i += 1;
            }
            if self.i < self.b.len() && self.b[self.i] == b'\n' && end != End::Line {
                self.i += 1;
            }
            self.fix();
            text.push_str(&self.s[start..self.i]);
        }
        flush(&mut text, &mut nodes);
        nodes
    }

    fn tag_name(&mut self) -> &'a str {
        let start = self.i;
        while self.i < self.b.len() && (is_ident(self.b[self.i]) || matches!(self.b[self.i], b'-' | b':' | b'.')) {
            self.i += 1;
        }
        self.fix();
        &self.s[start..self.i]
    }

    /// An element at the cursor (on its `<`); `<text>` adds its content instead.
    fn element(&mut self, nodes: &mut Vec<Node>) {
        let at = self.i;
        self.i += 1;
        let tag = self.tag_name().to_owned();
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            self.skip_ws();
            if self.i >= self.b.len() {
                break;
            }
            if self.starts("/>") {
                self.i += 2;
                self_closing = true;
                break;
            }
            if self.peek(0) == b'>' {
                self.i += 1;
                break;
            }
            if self.starts("@*") {
                self.skip_past("*@");
                continue;
            }
            let start = self.i;
            while self.i < self.b.len() && !self.b[self.i].is_ascii_whitespace() && !matches!(self.b[self.i], b'=' | b'>') && !self.starts("/>") {
                if self.b[self.i] == b'(' {
                    // `@onclick:preventDefault` is plain, but `@(expr)` as an attribute isn't a name.
                    self.balanced(b'(', b')');
                    continue;
                }
                self.i += 1;
            }
            self.fix();
            let name = self.s[start..self.i].to_owned();
            if name.is_empty() {
                self.i += 1;
                self.fix();
                continue;
            }
            self.skip_ws();
            let value = if self.peek(0) == b'=' {
                self.i += 1;
                self.skip_ws();
                Some(self.attr_value())
            } else {
                None
            };
            attrs.push(Attr { name, value });
        }
        let lower = tag.to_ascii_lowercase();
        let children = if self_closing || VOID.contains(&lower.as_str()) {
            Vec::new()
        } else if matches!(lower.as_str(), "script" | "style" | "textarea" | "title") {
            let start = self.i;
            let close = format!("</{lower}");
            let rest = self.s[start..].to_ascii_lowercase();
            let end = rest.find(&close).map_or(self.s.len(), |k| start + k);
            let raw = &self.s[start..end];
            self.i = end;
            self.skip_past(">");
            if lower == "style" || lower == "script" { vec![Node::Text(raw.to_owned())] } else { vec![Node::Text(decode_entities(raw))] }
        } else {
            self.open.push(lower.clone());
            let children = self.markup(End::Close(&tag));
            self.open.pop();
            children
        };
        if lower == "text" && attrs.is_empty() {
            nodes.extend(children);
        } else {
            nodes.push(Node::Element(Element { tag, attrs, children, at }));
        }
    }

    fn attr_value(&mut self) -> Vec<Part> {
        let quote = self.peek(0);
        let (start, end) = if quote == b'"' || quote == b'\'' {
            let start = self.i + 1;
            let mut j = start;
            while j < self.b.len() && self.b[j] != quote {
                // `@("a")` and `@(x ? "a" : "b")` hold quotes of their own.
                if self.b[j] == b'@' && self.b.get(j + 1) == Some(&b'(') {
                    let save = self.i;
                    self.i = j + 1;
                    self.balanced(b'(', b')');
                    j = self.i;
                    self.i = save;
                    continue;
                }
                j += 1;
            }
            self.i = (j + 1).min(self.b.len());
            (start, j.min(self.b.len()))
        } else {
            let start = self.i;
            while self.i < self.b.len() && !self.b[self.i].is_ascii_whitespace() && self.b[self.i] != b'>' && !self.starts("/>") {
                self.i += 1;
            }
            (start, self.i)
        };
        self.fix();
        let mut end = end;
        while end < self.s.len() && !self.s.is_char_boundary(end) {
            end += 1;
        }
        attr_parts(&self.s[start..end])
    }

    /// After an `@` in markup: an expression, a control block, a directive, a comment or a literal `@`.
    fn at(&mut self, nodes: &mut Vec<Node>, text: &mut String) {
        let at = self.i;
        let next = self.peek(1);
        if next == b'@' {
            self.i += 2;
            text.push('@');
            return;
        }
        if next == b'*' {
            self.skip_past("*@");
            return;
        }
        // An e-mail address: `name@host` is text.
        if at > 0 && is_ident(self.b[at - 1]) {
            self.i += 1;
            text.push('@');
            return;
        }
        if next == b'(' {
            self.i += 1;
            let code = self.balanced(b'(', b')').trim().to_owned();
            nodes.push(Node::Expr { code, at });
            return;
        }
        if next == b'{' {
            self.i += 2;
            let mut inner = self.code_block();
            nodes.append(&mut inner);
            return;
        }
        if next == b':' {
            self.i += 2;
            nodes.extend(self.markup(End::Line));
            return;
        }
        if !is_ident_start(next) {
            self.i += 1;
            text.push('@');
            return;
        }
        self.i += 1;
        let word = self.ident();
        match word {
            "code" | "functions" => {
                let save = self.i;
                self.skip_ws();
                if self.peek(0) == b'{' {
                    let body = self.balanced(b'{', b'}');
                    self.code.push(body.to_owned());
                } else {
                    self.i = save;
                    nodes.push(Node::Expr { code: word.to_owned(), at });
                }
            }
            "page" => {
                let line = self.rest_of_line();
                self.page.route = line.split('"').nth(1).map(str::to_owned);
            }
            "layout" => {
                let line = self.rest_of_line();
                self.page.layout = line.split(['.', ';']).rfind(|s| !s.trim().is_empty()).map(|s| s.trim().to_owned());
            }
            "using" if {
                let save = self.i;
                self.skip_ws();
                let paren = self.peek(0) == b'(';
                self.i = save;
                paren
            } =>
            {
                self.control(word, at, nodes)
            }
            "await" => {
                self.skip_ws();
                let rest = self.implicit();
                nodes.push(Node::Expr { code: format!("await {rest}"), at });
            }
            w if CONTROL.contains(&w) => self.control(w, at, nodes),
            w if DIRECTIVES.contains(&w) => {
                self.rest_of_line();
            }
            _ => {
                self.i = at + 1;
                let code = self.implicit();
                nodes.push(Node::Expr { code, at });
            }
        }
    }

    fn rest_of_line(&mut self) -> &'a str {
        let start = self.i;
        while self.i < self.b.len() && self.b[self.i] != b'\n' {
            self.i += 1;
        }
        self.fix();
        &self.s[start..self.i]
    }

    /// An implicit expression at the cursor: `a.b(c)[d]?.e`, stopping before a trailing period.
    fn implicit(&mut self) -> String {
        let start = self.i;
        loop {
            while self.i < self.b.len() && is_ident(self.b[self.i]) {
                self.i += 1;
            }
            match self.peek(0) {
                b'(' => {
                    self.balanced(b'(', b')');
                }
                b'[' => {
                    self.balanced(b'[', b']');
                }
                b'.' if is_ident_start(self.peek(1)) => self.i += 1,
                b'?' if self.peek(1) == b'.' && is_ident_start(self.peek(2)) => self.i += 2,
                b'!' if self.peek(1) == b'.' => self.i += 2,
                _ => break,
            }
            if self.i >= self.b.len() {
                break;
            }
            let c = self.peek(0);
            if !(is_ident(c) || matches!(c, b'(' | b'[' | b'.' | b'?' | b'!')) {
                break;
            }
        }
        self.fix();
        self.s[start..self.i].to_owned()
    }

    /// `if (...) { } else if (...) { } else { }` and the other control blocks, from after the keyword.
    fn control(&mut self, word: &str, at: usize, nodes: &mut Vec<Node>) {
        let mut label = word.to_owned();
        let mut block_at = at;
        loop {
            self.skip_ws();
            if self.peek(0) == b'(' {
                let cond = self.balanced(b'(', b')');
                label = format!("{label} ({})", collapse_ws(cond.trim()));
                self.skip_ws();
            }
            let children = if self.peek(0) == b'{' {
                self.i += 1;
                self.code_block()
            } else {
                Vec::new()
            };
            nodes.push(Node::Block { label: std::mem::take(&mut label), children, at: block_at });
            // What may follow: else, else if, catch, finally, do's while.
            let save = self.i;
            self.skip_ws();
            block_at = self.i;
            let next = if is_ident_start(self.peek(0)) { self.ident() } else { "" };
            match (word, next) {
                ("if", "else") => {
                    let save2 = self.i;
                    self.skip_ws();
                    if self.starts("if") && !is_ident(self.peek(2)) {
                        self.i += 2;
                        label = "else if".into();
                    } else {
                        self.i = save2;
                        label = "else".into();
                    }
                }
                ("try", "catch" | "finally") => label = next.to_owned(),
                ("do", "while") => {
                    self.skip_ws();
                    if self.peek(0) == b'(' {
                        self.balanced(b'(', b')');
                    }
                    self.skip_ws();
                    if self.peek(0) == b';' {
                        self.i += 1;
                    }
                    return;
                }
                _ => {
                    self.i = save;
                    return;
                }
            }
        }
    }

    /// The body of a C# block, the cursor just after its `{`: the markup in it, with nested control
    /// statements as blocks. The cursor ends after the matching `}`.
    fn code_block(&mut self) -> Vec<Node> {
        let mut nodes = Vec::new();
        // The last significant character: markup starts a statement only after one of these.
        let mut last = b'{';
        let mut stmt = self.i;
        while self.i < self.b.len() {
            if self.skip_csharp_literal() {
                continue;
            }
            let c = self.b[self.i];
            match c {
                b'}' => {
                    self.i += 1;
                    let tail = self.s[stmt..self.i - 1].trim();
                    if !tail.is_empty() {
                        self.code.push(tail.to_owned());
                    }
                    return nodes;
                }
                b'{' => {
                    let label = collapse_ws(self.s[stmt..self.i].trim());
                    self.i += 1;
                    let inner = self.code_block();
                    let keyword = label.split([' ', '(']).next().unwrap_or("");
                    if CONTROL.contains(&keyword) || matches!(keyword, "else" | "catch" | "finally" | "case" | "default" | "using") {
                        nodes.push(Node::Block { label, children: inner, at: stmt });
                    } else {
                        nodes.extend(inner);
                    }
                    last = b'}';
                    stmt = self.i;
                    continue;
                }
                b';' => {
                    self.code.push(self.s[stmt..=self.i].trim().to_owned());
                    self.i += 1;
                    last = b';';
                    stmt = self.i;
                    continue;
                }
                b'<' if is_ident_start(self.peek(1)) && matches!(last, b'{' | b'}' | b';' | b':' | b')') => {
                    self.element(&mut nodes);
                    last = b';';
                    stmt = self.i;
                    continue;
                }
                b'@' if self.peek(1) == b':' => {
                    self.i += 2;
                    nodes.extend(self.markup(End::Line));
                    last = b';';
                    stmt = self.i;
                    continue;
                }
                b'@' if self.peek(1) == b'<' => {
                    self.i += 1;
                    self.element(&mut nodes);
                    last = b';';
                    stmt = self.i;
                    continue;
                }
                b'@' if self.peek(1) == b'*' => {
                    self.skip_past("*@");
                    continue;
                }
                _ => {}
            }
            if !c.is_ascii_whitespace() {
                last = c;
            }
            // `else` and `do` end with a letter but come before a block or markup.
            if is_ident(c) {
                let start = self.i;
                while self.i < self.b.len() && is_ident(self.b[self.i]) {
                    self.i += 1;
                }
                self.fix();
                if matches!(&self.s[start..self.i], "else" | "do" | "try" | "finally") {
                    last = b')';
                }
                continue;
            }
            self.i += 1;
        }
        self.fix();
        nodes
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An attribute value split into text and `@expressions`.
pub fn attr_parts(value: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut p = Parser { s: value, b: value.as_bytes(), i: 0, open: Vec::new(), page: Page::default(), code: Vec::new() };
    let mut text = String::new();
    while p.i < p.b.len() {
        let c = p.b[p.i];
        if c == b'@' && p.peek(1) == b'@' {
            text.push('@');
            p.i += 2;
            continue;
        }
        let email = p.i > 0 && is_ident(p.b[p.i - 1]);
        if c == b'@' && !email && (p.peek(1) == b'(' || is_ident_start(p.peek(1))) {
            if !text.is_empty() {
                parts.push(Part::Text(decode_entities(&std::mem::take(&mut text))));
            }
            p.i += 1;
            let code = if p.peek(0) == b'(' { p.balanced(b'(', b')').trim().to_owned() } else { p.implicit() };
            parts.push(Part::Expr(code));
            continue;
        }
        let start = p.i;
        p.i += 1;
        p.fix();
        text.push_str(&value[start..p.i]);
    }
    if !text.is_empty() || parts.is_empty() {
        parts.push(Part::Text(decode_entities(&text)));
    }
    parts
}

/// Literal values assigned in C# code: fields, auto-properties with initializers and locals.
fn fields(code: &str, out: &mut HashMap<String, String>) {
    let b = code.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    let mut p = Parser { s: code, b, i: 0, open: Vec::new(), page: Page::default(), code: Vec::new() };
    while i < b.len() {
        p.i = i;
        if p.skip_csharp_literal() {
            i = p.i;
            continue;
        }
        let c = b[i];
        match c {
            b'{' => {
                // A property body `{ get; set; }` is followed by `= value;` at this level.
                depth += 1;
            }
            b'}' => depth -= 1,
            b'=' if depth == 0 && !matches!(b.get(i + 1), Some(b'=' | b'>')) && i > 0 && !matches!(b[i - 1], b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/') => {
                if let Some(name) = assigned_name(&code[..i])
                    && let Some(value) = literal(code[i + 1..].trim_start())
                {
                    out.insert(name, value);
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// The identifier assigned to by the code before an `=`: `int x`, `string Name { get; set; }`.
fn assigned_name(before: &str) -> Option<String> {
    let mut s = before.trim_end();
    if s.ends_with('}') {
        // An auto-property: skip its accessor body.
        let open = s.rfind('{')?;
        s = s[..open].trim_end();
    }
    let name: String = s.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
    let before_name = s[..s.len() - name.len()].trim_end();
    // `a.b = 1` and `x[0] = 1` are statements, not declarations of a value we can use.
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || before_name.ends_with('.') {
        return None;
    }
    Some(name)
}

/// A C# literal at the start of `s` (up to its `;`), as the text it shows.
fn literal(s: &str) -> Option<String> {
    let end = s.find([';', ',', ')']).unwrap_or(s.len());
    let raw = s[..end].trim();
    if let Some(rest) = raw.strip_prefix('@').filter(|r| r.starts_with('"')) {
        return Some(rest.trim_matches('"').replace("\"\"", "\""));
    }
    if raw.starts_with('"') {
        // Up to the closing quote (a `;` inside the string cut the slice short).
        let mut out = String::new();
        let mut chars = s[1..].chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(o) => out.push(o),
                    None => {}
                },
                c => out.push(c),
            }
        }
        return Some(out);
    }
    if raw.len() >= 3 && raw.starts_with('\'') && raw.ends_with('\'') {
        return Some(raw[1..raw.len() - 1].to_owned());
    }
    if raw == "true" || raw == "false" {
        return Some(if raw == "true" { "True".into() } else { "False".into() });
    }
    let number = raw.trim_end_matches(['m', 'M', 'f', 'F', 'd', 'D', 'L', 'l', 'u', 'U']);
    if !number.is_empty() && number.trim_start_matches('-').chars().all(|c| c.is_ascii_digit() || c == '.' || c == '_') && number.chars().any(|c| c.is_ascii_digit()) {
        return Some(number.replace('_', ""));
    }
    None
}

/// Decodes HTML character references.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest[1..].find(';').map(|e| e + 1).filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let c = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = name.strip_prefix('#') {
                dec.parse().ok().and_then(char::from_u32)
            } else {
                Some(match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => '\u{a0}',
                    "copy" => '©',
                    "reg" => '®',
                    "trade" => '™',
                    "hellip" => '…',
                    "mdash" => '—',
                    "ndash" => '–',
                    "times" => '×',
                    "laquo" => '«',
                    "raquo" => '»',
                    "middot" => '·',
                    "bull" => '•',
                    "euro" => '€',
                    "deg" => '°',
                    "larr" => '←',
                    "rarr" => '→',
                    "uarr" => '↑',
                    "darr" => '↓',
                    _ => return None,
                })
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
