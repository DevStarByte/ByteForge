//! A small CSS engine for the Razor preview: stylesheets parsed into rules with selectors (type, class,
//! id, attribute, `:first-child`, `:not()`, the four combinators), media queries evaluated for the
//! preview's width, and values read into lengths and colors (`var()`, `calc()`, `rem`, `rgb()`, …).
//! What it doesn't understand it leaves out, the way a browser drops an invalid declaration.

use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSel>,
    pub pseudo: Vec<Pseudo>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttrSel {
    pub name: String,
    /// The operator (`=`, `~=`, `^=`, `$=`, `*=`, `|=`) and value; None tests presence.
    pub test: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pseudo {
    FirstChild,
    LastChild,
    OnlyChild,
    Root,
    Empty,
    Checked,
    Disabled,
    Not(Vec<Compound>),
    /// A state the preview never shows (`:hover`, `::before`, …): the selector doesn't match.
    Never,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// Left to right; the combinator that joins each compound to the one before it (the first's is unused).
    pub parts: Vec<(Combinator, Compound)>,
    pub specificity: (u32, u32, u32),
    /// `::deep` was used: the subject may lie outside the component that owns the stylesheet.
    pub deep: bool,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub selector: Selector,
    pub decls: Rc<Vec<Decl>>,
    /// Position in the cascade (later wins at equal specificity).
    pub order: usize,
}

/// What media queries are evaluated against.
#[derive(Clone, Copy, Debug)]
pub struct Media {
    pub width: f32,
    pub dark: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    /// Rules by the class, id or tag of their subject (a key no element has never gets looked at).
    by_class: HashMap<String, Vec<usize>>,
    by_id: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    universal: Vec<usize>,
}

impl Sheet {
    pub fn parse(css: &str, media: Media) -> Sheet {
        let mut sheet = Sheet::default();
        let css = strip_comments(css);
        parse_rules(&css, media, &mut sheet);
        for (i, rule) in sheet.rules.iter().enumerate() {
            let subject = &rule.selector.parts.last().expect("a selector has a compound").1;
            if let Some(class) = subject.classes.first() {
                sheet.by_class.entry(class.clone()).or_default().push(i);
            } else if let Some(id) = &subject.id {
                sheet.by_id.entry(id.clone()).or_default().push(i);
            } else if let Some(tag) = &subject.tag {
                sheet.by_tag.entry(tag.clone()).or_default().push(i);
            } else {
                sheet.universal.push(i);
            }
        }
        sheet
    }

    /// The rules that may match an element with this tag, id and classes (the selector decides).
    pub fn candidates<'s>(&'s self, tag: &str, id: Option<&str>, classes: &[String]) -> impl Iterator<Item = &'s Rule> + 's {
        let mut ix: Vec<usize> = self.universal.clone();
        if let Some(v) = self.by_tag.get(tag) {
            ix.extend(v);
        }
        if let Some(v) = id.and_then(|id| self.by_id.get(id)) {
            ix.extend(v);
        }
        for class in classes {
            if let Some(v) = self.by_class.get(class) {
                ix.extend(v);
            }
        }
        ix.sort_unstable();
        ix.dedup();
        ix.into_iter().map(move |i| &self.rules[i])
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(k) = rest.find("/*") {
        out.push_str(&rest[..k]);
        match rest[k + 2..].find("*/") {
            Some(e) => rest = &rest[k + 2 + e + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The index just after the `}` matching the `{` at `open`.
fn block_end(s: &str, open: usize) -> usize {
    let mut depth = 0;
    let mut quote: Option<u8> = None;
    for (i, &c) in s.as_bytes().iter().enumerate().skip(open) {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

fn parse_rules(css: &str, media: Media, sheet: &mut Sheet) {
    let mut i = 0;
    let b = css.as_bytes();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b';' || b[i] == b'}') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let Some(open) = css[i..].find(['{', ';']).map(|k| k + i) else { break };
        let prelude = css[i..open].trim();
        if b[open] == b';' {
            // `@import`, `@charset`, … (statements without a block).
            i = open + 1;
            continue;
        }
        let end = block_end(css, open);
        let body = &css[open + 1..end.saturating_sub(1).max(open + 1)];
        if let Some(at) = prelude.strip_prefix('@') {
            let name = at.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("").to_ascii_lowercase();
            let query = at[name.len()..].trim();
            match name.as_str() {
                "media" if media_matches(query, media) => parse_rules(body, media, sheet),
                "supports" | "layer" | "container" | "document" => parse_rules(body, media, sheet),
                _ => {}
            }
        } else {
            let decls = Rc::new(parse_decls(body));
            if !decls.is_empty() {
                for sel in split_top(prelude, b',') {
                    if let Some(selector) = parse_selector(sel.trim()) {
                        let order = sheet.rules.len();
                        sheet.rules.push(Rule { selector, decls: decls.clone(), order });
                    }
                }
            }
        }
        i = end;
    }
}

/// Splits at `sep` outside parentheses, brackets and quotes.
pub fn split_top(s: &str, sep: u8) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut start = 0;
    for (i, &c) in s.as_bytes().iter().enumerate() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            _ if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Declarations of a block (or a `style` attribute).
pub fn parse_decls(body: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for decl in split_top(body, b';') {
        let Some((name, value)) = decl.split_once(':') else { continue };
        let name = name.trim();
        if name.is_empty() || name.contains(['{', '}']) {
            continue;
        }
        let mut value = value.trim();
        let mut important = false;
        if let Some(v) = value.strip_suffix("!important") {
            value = v.trim_end();
            important = true;
        }
        let name = if name.starts_with("--") { name.to_owned() } else { name.to_ascii_lowercase() };
        out.push(Decl { name, value: value.to_owned(), important });
    }
    out
}

fn media_matches(query: &str, media: Media) -> bool {
    split_top(query, b',').iter().any(|q| {
        let q = q.trim().to_ascii_lowercase();
        let (negate, q) = match q.strip_prefix("not ") {
            Some(rest) => (true, rest.trim().to_owned()),
            None => (false, q.strip_prefix("only ").unwrap_or(&q).trim().to_owned()),
        };
        let all = q.split(" and ").all(|part| {
            let part = part.trim();
            match part {
                "" | "all" | "screen" => true,
                "print" | "speech" => false,
                _ => match part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
                    Some(feature) => feature_matches(feature.trim(), media),
                    None => false,
                },
            }
        });
        all != negate
    })
}

fn feature_matches(feature: &str, media: Media) -> bool {
    let px = |v: &str| length_px(v.trim(), 16.0, 16.0, media.width);
    if let Some((name, value)) = feature.split_once(':') {
        let value = value.trim();
        return match name.trim() {
            "min-width" => px(value).is_some_and(|v| media.width >= v),
            "max-width" => px(value).is_some_and(|v| media.width <= v),
            "prefers-color-scheme" => (value == "dark") == media.dark,
            "prefers-reduced-motion" => value == "no-preference",
            "hover" => value == "hover",
            "pointer" => value == "fine",
            "orientation" => value == "landscape",
            "prefers-contrast" => value == "no-preference",
            _ => false,
        };
    }
    // Range syntax: `width >= 768px`, `768px <= width`.
    for op in [">=", "<=", ">", "<"] {
        if let Some((a, b)) = feature.split_once(op) {
            let (a, b) = (a.trim(), b.trim());
            let (value, flipped) = if a == "width" { (b, false) } else if b == "width" { (a, true) } else { return false };
            let Some(v) = px(value) else { return false };
            let w = media.width;
            let op = if flipped {
                match op {
                    ">=" => "<=",
                    "<=" => ">=",
                    ">" => "<",
                    _ => ">",
                }
            } else {
                op
            };
            return match op {
                ">=" => w >= v,
                "<=" => w <= v,
                ">" => w > v,
                _ => w < v,
            };
        }
    }
    false
}

pub fn parse_selector(s: &str) -> Option<Selector> {
    if s.is_empty() {
        return None;
    }
    let mut parts: Vec<(Combinator, Compound)> = Vec::new();
    let mut deep = false;
    let mut comb = Combinator::Descendant;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match c {
            b'>' => {
                comb = Combinator::Child;
                i += 1;
                continue;
            }
            b'+' => {
                comb = Combinator::Adjacent;
                i += 1;
                continue;
            }
            b'~' => {
                comb = Combinator::Sibling;
                i += 1;
                continue;
            }
            _ => {}
        }
        if s[i..].starts_with("::deep") {
            deep = true;
            i += 6;
            comb = Combinator::Descendant;
            continue;
        }
        let (compound, next) = parse_compound(s, i)?;
        if next == i {
            return None;
        }
        parts.push((std::mem::replace(&mut comb, Combinator::Descendant), compound));
        i = next;
    }
    if parts.is_empty() {
        return None;
    }
    let mut specificity = (0, 0, 0);
    for (_, c) in &parts {
        add_specificity(c, &mut specificity);
    }
    Some(Selector { parts, specificity, deep })
}

fn add_specificity(c: &Compound, s: &mut (u32, u32, u32)) {
    s.0 += c.id.is_some() as u32;
    s.1 += (c.classes.len() + c.attrs.len()) as u32;
    s.2 += c.tag.is_some() as u32;
    for p in &c.pseudo {
        match p {
            Pseudo::Not(inner) => {
                for i in inner {
                    add_specificity(i, s);
                }
            }
            _ => s.1 += 1,
        }
    }
}

fn ident_end(s: &str, mut i: usize) -> usize {
    let b = s.as_bytes();
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            i += 2;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80 {
            i += 1;
        } else {
            break;
        }
    }
    i.min(s.len())
}

fn unescape(s: &str) -> String {
    s.replace('\\', "")
}

fn parse_compound(s: &str, mut i: usize) -> Option<(Compound, usize)> {
    let b = s.as_bytes();
    let mut c = Compound::default();
    loop {
        if i >= b.len() {
            break;
        }
        match b[i] {
            b'*' => i += 1,
            b'.' => {
                let e = ident_end(s, i + 1);
                c.classes.push(unescape(&s[i + 1..e]));
                i = e;
            }
            b'#' => {
                let e = ident_end(s, i + 1);
                c.id = Some(unescape(&s[i + 1..e]));
                i = e;
            }
            b'[' => {
                let e = s[i..].find(']')? + i;
                let inner = &s[i + 1..e];
                let attr = match inner.find(['=', '~', '^', '$', '*', '|']) {
                    Some(k) => {
                        let op_end = if inner.as_bytes()[k] == b'=' { k + 1 } else { k + 2 };
                        let op = inner.get(k..op_end)?.to_owned();
                        let mut value = inner[op_end..].trim();
                        // `[type="text" i]`
                        if let Some(v) = value.strip_suffix(" i").or_else(|| value.strip_suffix(" s")) {
                            value = v.trim();
                        }
                        AttrSel { name: inner[..k].trim().to_ascii_lowercase(), test: Some((op, value.trim_matches(['"', '\'']).to_owned())) }
                    }
                    None => AttrSel { name: inner.trim().to_ascii_lowercase(), test: None },
                };
                c.attrs.push(attr);
                i = e + 1;
            }
            b':' => {
                let double = b.get(i + 1) == Some(&b':');
                let start = if double { i + 2 } else { i + 1 };
                if double && s[start..].starts_with("deep") {
                    break;
                }
                let e = ident_end(s, start);
                let name = s[start..e].to_ascii_lowercase();
                let mut arg = None;
                let mut next = e;
                if b.get(e) == Some(&b'(') {
                    let mut depth = 0;
                    let mut j = e;
                    while j < b.len() {
                        match b[j] {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    arg = Some(&s[e + 1..j.min(s.len())]);
                    next = (j + 1).min(s.len());
                }
                let pseudo = if double {
                    Pseudo::Never
                } else {
                    match (name.as_str(), arg) {
                        ("first-child", None) => Pseudo::FirstChild,
                        ("last-child", None) => Pseudo::LastChild,
                        ("only-child", None) => Pseudo::OnlyChild,
                        ("root", None) => Pseudo::Root,
                        ("empty", None) => Pseudo::Empty,
                        ("checked", None) => Pseudo::Checked,
                        ("disabled", None) => Pseudo::Disabled,
                        ("enabled" | "link" | "any-link", None) => Pseudo::Not(vec![]),
                        ("not", Some(arg)) => {
                            let mut list = Vec::new();
                            for sel in split_top(arg, b',') {
                                let (inner, end) = parse_compound(sel.trim(), 0)?;
                                if end != sel.trim().len() {
                                    return None;
                                }
                                list.push(inner);
                            }
                            Pseudo::Not(list)
                        }
                        ("is" | "where", Some(arg)) if !arg.contains([' ', '>', '+', '~']) => {
                            // A list of simple compounds: matched like :not(:not(...)) for one entry.
                            let list: Vec<&str> = split_top(arg, b',');
                            if list.len() != 1 {
                                Pseudo::Never
                            } else {
                                let (inner, _) = parse_compound(list[0].trim(), 0)?;
                                Pseudo::Not(vec![Compound { pseudo: vec![Pseudo::Not(vec![inner])], ..Compound::default() }])
                            }
                        }
                        _ => Pseudo::Never,
                    }
                };
                c.pseudo.push(pseudo);
                i = next;
            }
            ch if ch.is_ascii_alphabetic() || ch == b'_' || ch == b'-' => {
                let e = ident_end(s, i);
                c.tag = Some(s[i..e].to_ascii_lowercase());
                i = e;
            }
            _ => break,
        }
    }
    Some((c, i))
}

// ---- Values ----

/// An RGBA color, 0–255 per channel.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r, g, b, a: 1.0 }
    }
    pub const TRANSPARENT: Rgba = Rgba { r: 0, g: 0, b: 0, a: 0.0 };
}

/// Splits a value into its space-separated tokens (functions stay whole).
pub fn tokens(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = None;
    for (i, c) in value.char_indices() {
        match c {
            '(' => {
                depth += 1;
                start.get_or_insert(i);
            }
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    out.push(&value[s..i]);
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

/// A length in pixels: `px`, `rem` (16px), `em` (of `em`), `pt`, `vw`/`vh`, `calc()`. Percentages
/// aren't lengths here.
pub fn length_px(v: &str, em: f32, rem: f32, viewport: f32) -> Option<f32> {
    let v = v.trim();
    if v == "0" {
        return Some(0.0);
    }
    if let Some(inner) = v.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) {
        return Calc { s: inner.as_bytes(), i: 0, em, rem, viewport }.expr();
    }
    if let Some(inner) = v.strip_prefix("clamp(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, b',');
        if parts.len() == 3 {
            let (lo, mid, hi) = (length_px(parts[0], em, rem, viewport)?, length_px(parts[1], em, rem, viewport)?, length_px(parts[2], em, rem, viewport)?);
            return Some(mid.clamp(lo, hi.max(lo)));
        }
        return None;
    }
    for (fname, pick) in [("min(", f32::min as fn(f32, f32) -> f32), ("max(", f32::max)] {
        if let Some(inner) = v.strip_prefix(fname).and_then(|r| r.strip_suffix(')')) {
            let mut out: Option<f32> = None;
            for part in split_top(inner, b',') {
                let x = length_px(part, em, rem, viewport)?;
                out = Some(out.map_or(x, |o| pick(o, x)));
            }
            return out;
        }
    }
    let split = v.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(v.len());
    let (num, unit) = v.split_at(split);
    let n: f32 = num.parse().ok()?;
    Some(match unit {
        "px" => n,
        "rem" => n * rem,
        "em" => n * em,
        "pt" => n * 4.0 / 3.0,
        "vw" => n * viewport / 100.0,
        "vh" => n * 7.0,
        "ch" => n * em * 0.5,
        "ex" => n * em * 0.5,
        "" if n == 0.0 => 0.0,
        _ => return None,
    })
}

/// A tiny evaluator for `calc()` over lengths and numbers (no percentages).
struct Calc<'a> {
    s: &'a [u8],
    i: usize,
    em: f32,
    rem: f32,
    viewport: f32,
}

impl Calc<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn expr(&mut self) -> Option<f32> {
        let mut v = self.term()?;
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'+') => {
                    self.i += 1;
                    v += self.term()?;
                }
                Some(b'-') => {
                    self.i += 1;
                    v -= self.term()?;
                }
                _ => return Some(v),
            }
        }
    }
    fn term(&mut self) -> Option<f32> {
        let mut v = self.factor()?;
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'*') => {
                    self.i += 1;
                    v *= self.factor()?;
                }
                Some(b'/') => {
                    self.i += 1;
                    let d = self.factor()?;
                    if d == 0.0 {
                        return None;
                    }
                    v /= d;
                }
                _ => return Some(v),
            }
        }
    }
    fn factor(&mut self) -> Option<f32> {
        self.ws();
        if self.s.get(self.i) == Some(&b'(') {
            self.i += 1;
            let v = self.expr()?;
            self.ws();
            if self.s.get(self.i) == Some(&b')') {
                self.i += 1;
            }
            return Some(v);
        }
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'.' || self.s[self.i] == b'%') {
            self.i += 1;
        }
        let tok = std::str::from_utf8(&self.s[start..self.i]).ok()?;
        if let Ok(n) = tok.parse::<f32>() {
            return Some(n);
        }
        length_px(tok, self.em, self.rem, self.viewport)
    }
}

pub fn parse_color(v: &str, current: Rgba) -> Option<Rgba> {
    let v = v.trim();
    let lower = v.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        let d = |s: &str| u8::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 | 4 => {
                let ch: Vec<u8> = hex.chars().filter_map(|c| d(&format!("{c}{c}"))).collect();
                (ch.len() == hex.len()).then(|| Rgba { r: ch[0], g: ch[1], b: ch[2], a: ch.get(3).map_or(1.0, |a| *a as f32 / 255.0) })
            }
            6 | 8 => Some(Rgba {
                r: d(&hex[0..2])?,
                g: d(&hex[2..4])?,
                b: d(&hex[4..6])?,
                a: if hex.len() == 8 { d(&hex[6..8])? as f32 / 255.0 } else { 1.0 },
            }),
            _ => None,
        };
    }
    if let Some(open) = lower.find('(') {
        let fname = &lower[..open];
        let inner = lower[open + 1..].strip_suffix(')')?;
        let args: Vec<&str> = inner.split([',', ' ', '/']).map(str::trim).filter(|s| !s.is_empty()).collect();
        let num = |s: &str, scale: f32| -> Option<f32> {
            if let Some(p) = s.strip_suffix('%') { p.parse::<f32>().ok().map(|p| p / 100.0 * scale) } else { s.parse::<f32>().ok() }
        };
        let alpha = |s: Option<&&str>| -> Option<f32> { s.map_or(Some(1.0), |a| num(a, 1.0)) };
        return match fname {
            "rgb" | "rgba" if args.len() >= 3 => Some(Rgba {
                r: num(args[0], 255.0)?.round().clamp(0.0, 255.0) as u8,
                g: num(args[1], 255.0)?.round().clamp(0.0, 255.0) as u8,
                b: num(args[2], 255.0)?.round().clamp(0.0, 255.0) as u8,
                a: alpha(args.get(3))?.clamp(0.0, 1.0),
            }),
            "hsl" | "hsla" if args.len() >= 3 => {
                let h = args[0].trim_end_matches("deg").parse::<f32>().ok()?;
                let s = num(args[1], 1.0)?.min(1.0);
                let l = num(args[2], 1.0)?.min(1.0);
                let (r, g, b) = hsl_to_rgb(h, s, l);
                Some(Rgba { r, g, b, a: alpha(args.get(3))?.clamp(0.0, 1.0) })
            }
            _ => None,
        };
    }
    Some(match lower.as_str() {
        "transparent" => Rgba::TRANSPARENT,
        "currentcolor" => current,
        "black" => Rgba::rgb(0, 0, 0),
        "white" => Rgba::rgb(255, 255, 255),
        "red" => Rgba::rgb(255, 0, 0),
        "green" => Rgba::rgb(0, 128, 0),
        "blue" => Rgba::rgb(0, 0, 255),
        "yellow" => Rgba::rgb(255, 255, 0),
        "orange" => Rgba::rgb(255, 165, 0),
        "purple" => Rgba::rgb(128, 0, 128),
        "gray" | "grey" => Rgba::rgb(128, 128, 128),
        "silver" => Rgba::rgb(192, 192, 192),
        "lightgray" | "lightgrey" => Rgba::rgb(211, 211, 211),
        "darkgray" | "darkgrey" => Rgba::rgb(169, 169, 169),
        "gainsboro" => Rgba::rgb(220, 220, 220),
        "whitesmoke" => Rgba::rgb(245, 245, 245),
        "maroon" => Rgba::rgb(128, 0, 0),
        "navy" => Rgba::rgb(0, 0, 128),
        "teal" => Rgba::rgb(0, 128, 128),
        "olive" => Rgba::rgb(128, 128, 0),
        "lime" => Rgba::rgb(0, 255, 0),
        "aqua" | "cyan" => Rgba::rgb(0, 255, 255),
        "fuchsia" | "magenta" => Rgba::rgb(255, 0, 255),
        "pink" => Rgba::rgb(255, 192, 203),
        "brown" => Rgba::rgb(165, 42, 42),
        "gold" => Rgba::rgb(255, 215, 0),
        "indigo" => Rgba::rgb(75, 0, 130),
        "violet" => Rgba::rgb(238, 130, 238),
        "crimson" => Rgba::rgb(220, 20, 60),
        "tomato" => Rgba::rgb(255, 99, 71),
        "coral" => Rgba::rgb(255, 127, 80),
        "salmon" => Rgba::rgb(250, 128, 114),
        "steelblue" => Rgba::rgb(70, 130, 180),
        "royalblue" => Rgba::rgb(65, 105, 225),
        "dodgerblue" => Rgba::rgb(30, 144, 255),
        "skyblue" => Rgba::rgb(135, 206, 235),
        "lightblue" => Rgba::rgb(173, 216, 230),
        "darkblue" => Rgba::rgb(0, 0, 139),
        "darkred" => Rgba::rgb(139, 0, 0),
        "darkgreen" => Rgba::rgb(0, 100, 0),
        "lightgreen" => Rgba::rgb(144, 238, 144),
        "slategray" | "slategrey" => Rgba::rgb(112, 128, 144),
        "dimgray" | "dimgrey" => Rgba::rgb(105, 105, 105),
        "beige" => Rgba::rgb(245, 245, 220),
        "ivory" => Rgba::rgb(255, 255, 240),
        "khaki" => Rgba::rgb(240, 230, 140),
        "lavender" => Rgba::rgb(230, 230, 250),
        "linen" => Rgba::rgb(250, 240, 230),
        "aliceblue" => Rgba::rgb(240, 248, 255),
        "ghostwhite" => Rgba::rgb(248, 248, 255),
        "rebeccapurple" => Rgba::rgb(102, 51, 153),
        "firebrick" => Rgba::rgb(178, 34, 34),
        "seagreen" => Rgba::rgb(46, 139, 87),
        "forestgreen" => Rgba::rgb(34, 139, 34),
        "chocolate" => Rgba::rgb(210, 105, 30),
        "tan" => Rgba::rgb(210, 180, 140),
        "midnightblue" => Rgba::rgb(25, 25, 112),
        _ => return None,
    })
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let f = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (f(r), f(g), f(b))
}

/// Replaces `var(--name, fallback)` with the custom property's value; None if one is undefined and has
/// no fallback (the declaration is then invalid).
pub fn substitute_vars(value: &str, vars: &HashMap<String, String>) -> Option<String> {
    if !value.contains("var(") {
        return Some(value.to_owned());
    }
    let mut out = String::new();
    let mut rest = value;
    let mut guard = 0;
    while let Some(k) = rest.find("var(") {
        guard += 1;
        if guard > 64 {
            return None;
        }
        out.push_str(&rest[..k]);
        let inner_start = k + 4;
        let mut depth = 1;
        let mut end = rest.len();
        for (j, c) in rest[inner_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = inner_start + j;
                        break;
                    }
                }
                _ => {}
            }
        }
        let inner = &rest[inner_start..end];
        let (name, fallback) = match inner.find(',') {
            Some(c) => (inner[..c].trim(), Some(inner[c + 1..].trim())),
            None => (inner.trim(), None),
        };
        let resolved = match vars.get(name) {
            Some(v) => v.clone(),
            None => substitute_vars(fallback?, vars)?,
        };
        out.push_str(&resolved);
        rest = &rest[(end + 1).min(rest.len())..];
    }
    out.push_str(rest);
    Some(out)
}
