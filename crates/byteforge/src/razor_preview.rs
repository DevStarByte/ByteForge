//! Draws a Razor page's document (see `bf_core::razor::dom`) the way a browser lays it out, close enough
//! to judge a page by: blocks stacked, inline content flowing in lines, flexbox and simple grids, tables
//! with columns sized by their content, lists with markers, form controls in the browser's look (or
//! the app's Bootstrap), images from wwwroot. Control blocks (`@if`, `@foreach`) can be outlined and
//! labeled; expressions the preview can't know show as their code.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use bf_core::razor::css::Rgba;
use bf_core::razor::dom::{Align, DNode, Display, Doc, Justify, Kind, Len, Style, TextAlign, Transform};
use gpui::{AnyElement, App, Div, FontStyle, FontWeight, Hsla, Length, ObjectFit, SharedString, StrikethroughStyle, StyledImage, StyledText, TextRun, UnderlineStyle, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px, relative};

/// Called with the element under the mouse (None: none) as it moves.
pub type HoverHandler = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
/// Called with the element clicked and the click count.
pub type PickHandler = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

pub struct Ctx<'a> {
    pub doc: &'a Doc,
    /// Where `src` paths of images are looked up (the app's wwwroot folders).
    pub web_roots: Vec<PathBuf>,
    pub sans: SharedString,
    pub mono: SharedString,
    pub show_blocks: bool,
    pub hovered: Option<usize>,
    pub selected: Option<usize>,
    pub accent: Hsla,
    pub on_hover: HoverHandler,
    pub on_pick: PickHandler,
}

pub fn color(c: Rgba) -> Hsla {
    gpui::Rgba { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a }.into()
}

/// The page: the document's `<body>` (its background fills the page).
pub fn render(ctx: &Ctx) -> AnyElement {
    let body = ctx.doc.body;
    let html_bg = ctx.doc.nodes[0].style.background;
    let body_el = block_element(ctx, body).unwrap_or_else(|| div().into_any_element());
    div().size_full().min_h_full().flex().flex_col().bg(color(html_bg.or(ctx.doc.nodes[body].style.background).unwrap_or(Rgba::rgb(255, 255, 255)))).child(body_el).into_any_element()
}

fn length(l: Len) -> Option<Length> {
    match l {
        Len::Auto => None,
        Len::Px(p) => Some(px(p).into()),
        Len::Pct(p) => Some(relative(p).into()),
    }
}

/// The box properties of `s` on `d`: margins, padding, border, background, sizes, text style.
fn boxed(mut d: Div, s: &Style) -> Div {
    {
        let st = d.style();
        let m = |l: Len| -> Length {
            match l {
                Len::Auto => Length::Auto,
                Len::Px(p) => px(p).into(),
                Len::Pct(p) => relative(p).into(),
            }
        };
        st.margin.top = Some(m(s.margin[0]));
        st.margin.right = Some(m(s.margin[1]));
        st.margin.bottom = Some(m(s.margin[2]));
        st.margin.left = Some(m(s.margin[3]));
        st.padding.top = Some(px(s.padding[0]).into());
        st.padding.right = Some(px(s.padding[1]).into());
        st.padding.bottom = Some(px(s.padding[2]).into());
        st.padding.left = Some(px(s.padding[3]).into());
        st.border_widths.top = Some(px(s.border[0]).into());
        st.border_widths.right = Some(px(s.border[1]).into());
        st.border_widths.bottom = Some(px(s.border[2]).into());
        st.border_widths.left = Some(px(s.border[3]).into());
        st.flex_grow = Some(s.grow);
        st.flex_shrink = Some(s.shrink);
        if let Some(b) = length(s.basis) {
            st.flex_basis = Some(b);
        }
    }
    if s.border.iter().any(|b| *b > 0.0) {
        let side = s.border.iter().position(|b| *b > 0.0).unwrap_or(0);
        d = d.border_color(color(s.border_color[side]));
    }
    if s.radius > 0.0 {
        d = d.rounded(px(s.radius));
    }
    if let Some((angle, a, b)) = s.gradient {
        d = d.bg(linear_gradient(angle, linear_color_stop(color(a), 0.0), linear_color_stop(color(b), 1.0)));
    } else if let Some(bg) = s.background {
        d = d.bg(color(bg));
    }
    if let Some(w) = length(s.width) {
        d = d.w(w);
    }
    if let Some(h) = length(s.height) {
        d = d.h(h);
    }
    if let Some(w) = length(s.min_width) {
        d = d.min_w(w);
    }
    if let Some(h) = length(s.min_height) {
        d = d.min_h(h);
    }
    if let Some(w) = length(s.max_width) {
        d = d.max_w(w);
    }
    if let Some(h) = length(s.max_height) {
        d = d.max_h(h);
    }
    if s.opacity < 1.0 {
        d = d.opacity(s.opacity);
    }
    if s.overflow_hidden {
        d = d.overflow_hidden();
    }
    if s.shadow {
        d = d.shadow_sm();
    }
    if !s.visible {
        d = d.invisible();
    }
    if let Some(a) = s.align_self {
        d.style().align_self = Some(align_items(a).into_self());
    }
    d = d.text_color(color(s.color)).text_size(px(s.font_size)).line_height(relative(s.line_height));
    d = match s.text_align {
        TextAlign::Center => d.text_center(),
        TextAlign::Right => d.text_right(),
        _ => d.text_left(),
    };
    if s.nowrap {
        d = d.whitespace_nowrap();
    }
    d
}

trait IntoSelf {
    fn into_self(self) -> gpui::AlignSelf;
}

impl IntoSelf for gpui::AlignItems {
    fn into_self(self) -> gpui::AlignSelf {
        match self {
            gpui::AlignItems::Start | gpui::AlignItems::FlexStart => gpui::AlignSelf::FlexStart,
            gpui::AlignItems::End | gpui::AlignItems::FlexEnd => gpui::AlignSelf::FlexEnd,
            gpui::AlignItems::Center => gpui::AlignSelf::Center,
            gpui::AlignItems::Baseline => gpui::AlignSelf::Baseline,
            gpui::AlignItems::Stretch => gpui::AlignSelf::Stretch,
        }
    }
}

fn align_items(a: Align) -> gpui::AlignItems {
    match a {
        Align::Stretch => gpui::AlignItems::Stretch,
        Align::Start => gpui::AlignItems::FlexStart,
        Align::Center => gpui::AlignItems::Center,
        Align::End => gpui::AlignItems::FlexEnd,
        Align::Baseline => gpui::AlignItems::Baseline,
    }
}

fn justify(mut d: Div, j: Justify) -> Div {
    d.style().justify_content = Some(match j {
        Justify::Start => gpui::JustifyContent::FlexStart,
        Justify::Center => gpui::JustifyContent::Center,
        Justify::End => gpui::JustifyContent::FlexEnd,
        Justify::Between => gpui::JustifyContent::SpaceBetween,
        Justify::Around => gpui::JustifyContent::SpaceAround,
        Justify::Evenly => gpui::JustifyContent::SpaceEvenly,
    });
    d
}

/// Mouse handling and the hover / selection outline of element `ix`.
fn interactive(ctx: &Ctx, ix: usize, d: Div) -> Div {
    let hover = ctx.on_hover.clone();
    let pick = ctx.on_pick.clone();
    let mut d = d
        .relative()
        .debug_selector(move || format!("razor-el-{ix}"))
        .on_mouse_move(move |_, w, cx| {
            cx.stop_propagation();
            hover(Some(ix), w, cx);
        })
        .on_mouse_down(gpui::MouseButton::Left, move |e, w, cx| {
            cx.stop_propagation();
            pick(ix, e.click_count, w, cx);
        });
    let (hovered, selected) = (ctx.hovered == Some(ix), ctx.selected == Some(ix));
    if hovered || selected {
        let accent = ctx.accent;
        let mut outline = div().absolute().top_0().left_0().size_full().border_color(accent);
        outline = if selected { outline.border_2() } else { outline.border_1().bg(Hsla { a: 0.08, ..accent }) };
        d = d.child(outline);
    }
    d
}

fn is_block_level(node: &DNode) -> bool {
    match &node.kind {
        Kind::Text(_) | Kind::Expr(_) => false,
        Kind::Block(_) | Kind::Component(_) => true,
        Kind::Element { tag, .. } if tag == "br" => false,
        Kind::Element { .. } => !node.style.display.is_inline_level() && node.style.display != Display::None,
    }
}

/// The element `ix` as a block box (whatever its display, for when its parent wants a box).
fn block_element(ctx: &Ctx, ix: usize) -> Option<AnyElement> {
    let node = &ctx.doc.nodes[ix];
    let s = &node.style;
    if s.display == Display::None {
        return None;
    }
    match &node.kind {
        Kind::Text(_) | Kind::Expr(_) => {
            let line = inline_line(ctx, &[ix], s)?;
            return Some(line);
        }
        Kind::Block(label) => return Some(razor_block(ctx, ix, label, false)),
        Kind::Component(name) => return Some(razor_block(ctx, ix, &format!("<{name}>"), true)),
        Kind::Element { .. } => {}
    }
    let tag = node.tag().unwrap_or("");
    let d = match tag {
        "img" => return Some(interactive(ctx, ix, boxed(div(), s).child(image(ctx, node))).into_any_element()),
        "svg" => {
            let w = node.attr("width").and_then(|w| w.parse::<f32>().ok()).unwrap_or(s.font_size);
            let h = node.attr("height").and_then(|h| h.parse::<f32>().ok()).unwrap_or(w);
            let mut d = boxed(div(), s);
            if s.width == Len::Auto {
                d = d.w(px(w));
            }
            if s.height == Len::Auto {
                d = d.h(px(h));
            }
            return Some(interactive(ctx, ix, d.rounded(px(2.)).bg(Hsla { a: 0.15, ..color(s.color) })).into_any_element());
        }
        "input" => return input(ctx, ix),
        "textarea" => return Some(textarea(ctx, ix)),
        "select" => return Some(select(ctx, ix)),
        _ if s.display == Display::Table => return Some(table(ctx, ix)),
        _ => boxed(div(), s),
    };
    let children = &node.children;
    let d = match s.display {
        Display::Flex | Display::InlineFlex => {
            let mut d = d.flex();
            d = if s.column { if s.reverse { d.flex_col_reverse() } else { d.flex_col() } } else if s.reverse { d.flex_row_reverse() } else { d.flex_row() };
            if s.wrap {
                d = d.flex_wrap();
            }
            d.style().align_items = Some(align_items(s.align_items));
            let mut d = justify(d, s.justify).gap_y(px(s.gap[0])).gap_x(px(s.gap[1]));
            for &c in children {
                let child = &ctx.doc.nodes[c];
                if let Kind::Text(t) = &child.kind
                    && t.trim().is_empty()
                {
                    continue;
                }
                if let Some(el) = block_element(ctx, c) {
                    d = d.child(el);
                }
            }
            d
        }
        Display::Grid if s.grid_columns.is_some() => {
            let n = s.grid_columns.unwrap_or(1).max(1);
            let items: Vec<usize> = children.iter().copied().filter(|&c| !matches!(&ctx.doc.nodes[c].kind, Kind::Text(t) if t.trim().is_empty())).collect();
            let mut d = d.flex().flex_col().gap(px(s.gap[0]));
            for row in items.chunks(n) {
                let mut r = div().flex().flex_row().w_full().gap(px(s.gap[1]));
                for &c in row {
                    let cell = div().flex_1().flex_basis(px(0.)).min_w_0().flex().flex_col().children(block_element(ctx, c));
                    r = r.child(cell);
                }
                for _ in row.len()..n {
                    r = r.child(div().flex_1().flex_basis(px(0.)));
                }
                d = d.child(r);
            }
            d
        }
        Display::ListItem => {
            let content = flow(ctx, children, s, div().flex().flex_col().flex_1().min_w_0());
            let mut row = d.flex().flex_row();
            if let Some(marker) = list_marker(ctx, ix) {
                let w = s.font_size * 1.6;
                row = row.child(div().flex_none().w(px(w)).ml(px(-w)).pr(px(s.font_size * 0.4)).text_right().child(marker));
            }
            row.child(content)
        }
        Display::Inline | Display::InlineBlock => {
            // A box inside a line (a badge, a button): its content flows on its own.
            flow(ctx, children, s, d.flex().flex_col())
        }
        _ => flow(ctx, children, s, d.flex().flex_col()),
    };
    if tag == "hr" && s.border.iter().all(|b| *b == 0.0) {
        return Some(d.h(px(1.)).bg(gpui::rgb(0x8c8c8c)).into_any_element());
    }
    Some(interactive(ctx, ix, d).into_any_element())
}

/// Block flow: block children stacked, runs of inline content between them in lines.
fn flow(ctx: &Ctx, children: &[usize], s: &Style, mut d: Div) -> Div {
    let mut run: Vec<usize> = Vec::new();
    let flush = |run: &mut Vec<usize>, d: Div| -> Div {
        if run.is_empty() {
            return d;
        }
        let line = inline_line(ctx, run, s);
        run.clear();
        match line {
            Some(l) => d.child(l),
            None => d,
        }
    };
    for &c in children {
        let node = &ctx.doc.nodes[c];
        if node.style.display == Display::None && matches!(node.kind, Kind::Element { .. }) {
            continue;
        }
        if is_block_level(node) {
            d = flush(&mut run, d);
            if let Some(el) = block_element(ctx, c) {
                d = d.child(el);
            }
        } else {
            run.push(c);
        }
    }
    flush(&mut run, d)
}

/// A piece of a line: text with its style, or a box of its own.
enum Piece {
    Text { text: String, style: Box<Style>, expr: bool },
    Break,
    Box(usize),
}

fn transform(text: &str, t: Transform) -> String {
    match t {
        Transform::None => text.to_owned(),
        Transform::Upper => text.to_uppercase(),
        Transform::Lower => text.to_lowercase(),
        Transform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = c.is_whitespace();
            }
            out
        }
    }
}

fn collect_pieces(ctx: &Ctx, ix: usize, out: &mut Vec<Piece>, base_size: f32) {
    let node = &ctx.doc.nodes[ix];
    match &node.kind {
        Kind::Text(t) => out.push(Piece::Text { text: transform(t, node.style.transform), style: Box::new(node.style.clone()), expr: false }),
        Kind::Expr(code) => {
            let shown = if code.chars().count() > 48 { format!("@{}…", code.chars().take(47).collect::<String>()) } else { format!("@{code}") };
            out.push(Piece::Text { text: shown, style: Box::new(node.style.clone()), expr: true });
        }
        Kind::Element { tag, .. } if tag == "br" => out.push(Piece::Break),
        Kind::Element { tag, .. } => {
            let s = &node.style;
            if s.display == Display::None {
                return;
            }
            let replaced = matches!(tag.as_str(), "img" | "svg" | "input" | "select" | "textarea" | "button");
            // Plain inline elements (strong, em, a, span) flow as text; anything with a box is a box.
            if s.display == Display::Inline && !replaced && !s.has_box() && (s.font_size - base_size).abs() < 0.5 && ctx.hovered != Some(ix) && ctx.selected != Some(ix) {
                for &c in &node.children {
                    collect_pieces(ctx, c, out, base_size);
                }
            } else {
                out.push(Piece::Box(ix));
            }
        }
        Kind::Block(_) | Kind::Component(_) => out.push(Piece::Box(ix)),
    }
}

/// A line of inline content: text runs merged into wrapping text, boxes between them.
fn inline_line(ctx: &Ctx, run: &[usize], s: &Style) -> Option<AnyElement> {
    let mut pieces = Vec::new();
    for &ix in run {
        collect_pieces(ctx, ix, &mut pieces, s.font_size);
    }
    // White space collapses: runs become one space, none at the line's ends.
    let mut parts: Vec<AnyElement> = Vec::new();
    let mut text = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut last_space = true;
    let flush_text = |text: &mut String, runs: &mut Vec<TextRun>, parts: &mut Vec<AnyElement>| {
        while text.ends_with(' ') && !s.pre {
            text.pop();
            if let Some(r) = runs.last_mut() {
                r.len -= 1;
                if r.len == 0 {
                    runs.pop();
                }
            }
        }
        if !text.is_empty() {
            let t = std::mem::take(text);
            parts.push(StyledText::new(t).with_runs(std::mem::take(runs)).into_any_element());
        }
        runs.clear();
    };
    let has_box = pieces.iter().any(|p| matches!(p, Piece::Box(_)));
    for piece in pieces {
        match piece {
            Piece::Text { text: t, style, expr } => {
                let mut shown = String::new();
                if style.pre {
                    shown = t;
                } else {
                    for c in t.chars() {
                        if c.is_whitespace() && c != '\u{a0}' {
                            if !last_space {
                                shown.push(' ');
                                last_space = true;
                            }
                        } else {
                            shown.push(c);
                            last_space = false;
                        }
                    }
                }
                if shown.is_empty() {
                    continue;
                }
                runs.push(text_run(ctx, &style, shown.len(), expr));
                text.push_str(&shown);
            }
            Piece::Break => {
                text.push('\n');
                runs.push(text_run(ctx, s, 1, false));
                last_space = true;
            }
            Piece::Box(ix) => {
                flush_text(&mut text, &mut runs, &mut parts);
                if let Some(el) = block_element(ctx, ix) {
                    parts.push(el);
                }
                last_space = false;
            }
        }
    }
    flush_text(&mut text, &mut runs, &mut parts);
    if parts.is_empty() {
        return None;
    }
    if !has_box && parts.len() == 1 {
        return parts.pop().map(|p| div().w_full().child(p).into_any_element());
    }
    let mut line = div().w_full().flex().flex_row().flex_wrap().items_baseline().gap_y(px(2.));
    line = match s.text_align {
        TextAlign::Center => line.justify_center(),
        TextAlign::Right => line.justify_end(),
        _ => line,
    };
    Some(line.children(parts).into_any_element())
}

fn text_run(ctx: &Ctx, s: &Style, len: usize, expr: bool) -> TextRun {
    let family = if s.mono || expr { ctx.mono.clone() } else { ctx.sans.clone() };
    let fg = color(s.color);
    TextRun {
        len,
        font: gpui::Font {
            weight: FontWeight(s.weight as f32),
            style: if s.italic { FontStyle::Italic } else { FontStyle::Normal },
            ..gpui::font(family)
        },
        color: if expr { gpui::rgb(0x7a3e9d).into() } else { fg },
        background_color: expr.then_some(gpui::rgba(0x7a3e9d1f).into()),
        underline: (s.underline && !expr).then_some(UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false }),
        strikethrough: s.strike.then_some(StrikethroughStyle { thickness: px(1.), color: Some(fg) }),
    }
}

/// A Razor control block (or a component the preview can't draw): its content, outlined and labeled
/// when blocks are shown.
fn razor_block(ctx: &Ctx, ix: usize, label: &str, component: bool) -> AnyElement {
    let node = &ctx.doc.nodes[ix];
    let s = &node.style;
    if !ctx.show_blocks && !component {
        return flow(ctx, &node.children, s, div().flex().flex_col()).into_any_element();
    }
    let tint = if component { gpui::rgb(0x6b7280).into() } else { gpui::rgb(0x7a3e9d).into() };
    let tint: Hsla = tint;
    let caption = div()
        .flex_none()
        .px(px(4.))
        .text_size(px(11.))
        .line_height(relative(1.4))
        .font_family(ctx.mono.clone())
        .text_color(tint)
        .child(if component { label.to_owned() } else { format!("@{label}") });
    let content = flow(ctx, &node.children, s, div().flex().flex_col());
    let empty = node.children.iter().all(|&c| matches!(&ctx.doc.nodes[c].kind, Kind::Text(t) if t.trim().is_empty()));
    let d = div().my(px(2.)).p(px(2.)).flex().flex_col().border_1().border_dashed().border_color(Hsla { a: 0.5, ..tint }).rounded(px(3.)).child(caption);
    let d = if empty { d } else { d.child(content) };
    interactive(ctx, ix, d).into_any_element()
}

fn list_marker(ctx: &Ctx, ix: usize) -> Option<String> {
    let s = &ctx.doc.nodes[ix].style;
    let n = || {
        let parent = ctx.doc.nodes[ix].parent?;
        let mut count = 0;
        let start = ctx.doc.nodes[parent].attr("start").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1);
        for &c in &ctx.doc.nodes[parent].children {
            if ctx.doc.nodes[c].tag() == Some("li") {
                if c == ix {
                    return Some(start + count);
                }
                count += 1;
            }
        }
        None
    };
    Some(match s.list_style.as_str() {
        "none" => return None,
        "decimal" => format!("{}.", n().unwrap_or(1)),
        "lower-alpha" | "lower-latin" => format!("{}.", (b'a' + ((n().unwrap_or(1) - 1) % 26) as u8) as char),
        "upper-alpha" | "upper-latin" => format!("{}.", (b'A' + ((n().unwrap_or(1) - 1) % 26) as u8) as char),
        "circle" => "◦".into(),
        "square" => "▪".into(),
        _ => "•".into(),
    })
}

fn image(ctx: &Ctx, node: &DNode) -> AnyElement {
    let src = node.attr("src").unwrap_or("");
    let alt = node.attr("alt").unwrap_or("").to_owned();
    let w = node.attr("width").and_then(|v| v.trim_end_matches("px").parse::<f32>().ok());
    let h = node.attr("height").and_then(|v| v.trim_end_matches("px").parse::<f32>().ok());
    let s = node.style.clone();
    let fallback = move || -> AnyElement {
        let mut d = div().px(px(4.)).border_1().border_color(gpui::rgb(0xbbbbbb)).text_size(px(12.)).text_color(gpui::rgb(0x777777)).child(if alt.is_empty() { "image".to_owned() } else { alt.clone() });
        if let Some(w) = w {
            d = d.w(px(w));
        }
        if let Some(h) = h {
            d = d.h(px(h));
        }
        d.into_any_element()
    };
    let local = (!src.contains("://") && !src.starts_with("data:") && !src.is_empty())
        .then(|| {
            let rel = src.trim_start_matches("./").trim_start_matches('/').split(['?', '#']).next().unwrap_or("").replace("%20", " ");
            ctx.web_roots.iter().map(|r| r.join(&rel)).find(|p| p.is_file())
        })
        .flatten();
    match local {
        Some(path) => {
            let mut i = img(path).object_fit(ObjectFit::Contain).with_fallback(fallback);
            match (length(s.width).or(w.map(|w| px(w).into())), length(s.height).or(h.map(|h| px(h).into()))) {
                (Some(w), Some(h)) => i = i.w(w).h(h),
                (Some(w), None) => i = i.w(w),
                (None, Some(h)) => i = i.h(h),
                (None, None) => i = i.max_w_full(),
            }
            i.into_any_element()
        }
        None => fallback(),
    }
}

fn control_text(ctx: &Ctx, s: &Style, text: String, muted: bool) -> AnyElement {
    let fg = if muted { Hsla { a: 0.55, ..color(s.color) } } else { color(s.color) };
    div().font_family(if s.mono { ctx.mono.clone() } else { ctx.sans.clone() }).text_color(fg).whitespace_nowrap().overflow_hidden().child(text).into_any_element()
}

fn input(ctx: &Ctx, ix: usize) -> Option<AnyElement> {
    let node = &ctx.doc.nodes[ix];
    let s = &node.style;
    let kind = node.attr("type").unwrap_or("text").to_ascii_lowercase();
    let mut d = boxed(div(), s);
    let el = match kind.as_str() {
        "hidden" => return None,
        "checkbox" | "radio" => {
            let checked = node.attr("checked").is_some();
            let mut d = d.flex().items_center().justify_center();
            if s.width == Len::Auto {
                d = d.w(px(13.)).h(px(13.));
            }
            if checked {
                let mark: Hsla = if s.background.is_some_and(|b| b.r < 128 || b.g < 128) { gpui::white() } else { gpui::rgb(0x0d6efd).into() };
                d = if kind == "radio" { d.child(div().size(px(6.)).rounded_full().bg(mark)) } else { d.child(div().text_size(px(10.)).line_height(relative(1.)).text_color(mark).child("✓")) };
                if s.background.is_none_or(|b| b.r > 200 && b.g > 200 && b.b > 200) {
                    d = d.bg(gpui::rgb(0x0d6efd)).border_color(gpui::rgb(0x0d6efd));
                    d = d.text_color(gpui::white());
                }
            }
            d
        }
        "submit" | "button" | "reset" => {
            let label = node.attr("value").map(str::to_owned).unwrap_or_else(|| if kind == "reset" { "Reset".into() } else if kind == "submit" { "Submit".into() } else { String::new() });
            d.flex().justify_center().child(control_text(ctx, s, label, false))
        }
        "range" => {
            if s.width == Len::Auto {
                d = d.w(px(129.));
            }
            d.flex().items_center().child(div().w_full().h(px(4.)).rounded(px(2.)).bg(gpui::rgb(0xcccccc)).child(div().w(relative(0.5)).h_full().rounded(px(2.)).bg(gpui::rgb(0x0d6efd))))
        }
        "color" => {
            let c = node.attr("value").and_then(|v| bf_core::razor::css::parse_color(v, Rgba::rgb(0, 0, 0))).unwrap_or(Rgba::rgb(0, 0, 0));
            if s.width == Len::Auto {
                d = d.w(px(50.)).h(px(27.));
            }
            d.p(px(3.)).child(div().size_full().bg(color(c)))
        }
        "file" => d.flex().gap(px(6.)).items_center().child(div().px(px(6.)).border_1().border_color(gpui::rgb(0x767676)).rounded(px(3.)).bg(gpui::rgb(0xefefef)).child("Choose File")).child(control_text(ctx, s, "No file chosen".into(), true)),
        _ => {
            if s.width == Len::Auto {
                d = d.w(px(160.));
            }
            let value = node.attr("value").filter(|v| !v.is_empty());
            let (text, muted) = match (value, kind.as_str()) {
                (Some(v), "password") => ("•".repeat(v.chars().count()), false),
                (Some(v), _) => (v.to_owned(), false),
                (None, "date") => ("mm/dd/yyyy".into(), false),
                (None, "datetime-local") => ("mm/dd/yyyy, --:-- --".into(), false),
                (None, "time") => ("--:-- --".into(), false),
                (None, _) => (node.attr("placeholder").unwrap_or("").to_owned(), true),
            };
            let line = if text.is_empty() { "\u{a0}".to_owned() } else { text };
            d.flex().flex_col().justify_center().child(control_text(ctx, s, line, muted))
        }
    };
    Some(interactive(ctx, ix, el).into_any_element())
}

fn textarea(ctx: &Ctx, ix: usize) -> AnyElement {
    let node = &ctx.doc.nodes[ix];
    let s = &node.style;
    let rows = node.attr("rows").and_then(|r| r.parse::<f32>().ok()).unwrap_or(2.0);
    let mut d = boxed(div(), s);
    if s.width == Len::Auto {
        d = d.w(px(180.));
    }
    if s.height == Len::Auto && s.min_height == Len::Auto {
        d = d.min_h(px(rows * s.font_size * s.line_height + s.padding[0] + s.padding[2]));
    }
    let value = node.attr("value").map(str::to_owned).unwrap_or_else(|| ctx.doc.text(ix));
    let (text, muted) = if value.trim().is_empty() { (node.attr("placeholder").unwrap_or("").to_owned(), true) } else { (value, false) };
    let fg = if muted { Hsla { a: 0.55, ..color(s.color) } } else { color(s.color) };
    interactive(ctx, ix, d.text_color(fg).font_family(if s.mono { ctx.mono.clone() } else { ctx.sans.clone() }).child(text)).into_any_element()
}

fn select(ctx: &Ctx, ix: usize) -> AnyElement {
    let node = &ctx.doc.nodes[ix];
    let s = &node.style;
    let mut options = Vec::new();
    fn walk(doc: &Doc, ix: usize, out: &mut Vec<usize>) {
        for &c in &doc.nodes[ix].children {
            match doc.nodes[c].tag() {
                Some("option") => out.push(c),
                _ => walk(doc, c, out),
            }
        }
    }
    walk(ctx.doc, ix, &mut options);
    let value = node.attr("value");
    let chosen = options
        .iter()
        .find(|&&o| ctx.doc.nodes[o].attr("selected").is_some())
        .or_else(|| value.and_then(|v| options.iter().find(|&&o| ctx.doc.nodes[o].attr("value") == Some(v))))
        .or(options.first())
        .map(|&o| ctx.doc.text(o).split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let d = boxed(div(), s).flex().flex_row().items_center().gap(px(6.));
    let d = d.child(div().flex_1().min_w_0().child(control_text(ctx, s, if chosen.is_empty() { "\u{a0}".into() } else { chosen }, false))).child(div().flex_none().text_size(px(s.font_size * 0.8)).child("▾"));
    interactive(ctx, ix, d).into_any_element()
}

/// The rows of a table, through its row groups and Razor blocks.
fn table_rows(doc: &Doc, ix: usize, out: &mut Vec<usize>) {
    for &c in &doc.nodes[ix].children {
        let n = &doc.nodes[c];
        match &n.kind {
            Kind::Element { tag, .. } if tag == "tr" => out.push(c),
            Kind::Element { tag, .. } if tag == "caption" => {}
            Kind::Element { .. } | Kind::Block(_) => table_rows(doc, c, out),
            _ => {}
        }
    }
}

fn row_cells(doc: &Doc, ix: usize, out: &mut Vec<usize>) {
    for &c in &doc.nodes[ix].children {
        match &doc.nodes[c].kind {
            Kind::Element { tag, .. } if tag == "td" || tag == "th" => out.push(c),
            Kind::Block(_) => row_cells(doc, c, out),
            _ => {}
        }
    }
}

/// A table: rows of cells, each column as wide as its longest content suggests.
fn table(ctx: &Ctx, ix: usize) -> AnyElement {
    let doc = ctx.doc;
    let node = &doc.nodes[ix];
    let mut rows = Vec::new();
    table_rows(doc, ix, &mut rows);
    let cells: Vec<Vec<usize>> = rows
        .iter()
        .map(|&r| {
            let mut c = Vec::new();
            row_cells(doc, r, &mut c);
            c
        })
        .collect();
    let span = |c: usize| doc.nodes[c].attr("colspan").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1);
    let columns = cells.iter().map(|r| r.iter().map(|&c| span(c)).sum::<usize>()).max().unwrap_or(0);
    let mut weights = vec![3.0f32; columns];
    for row in &cells {
        let mut col = 0;
        for &c in row {
            if span(c) == 1
                && let Some(w) = weights.get_mut(col)
            {
                *w = w.max((doc.text(c).split_whitespace().collect::<Vec<_>>().join(" ").chars().count() as f32).clamp(3.0, 40.0));
            }
            col += span(c);
        }
    }
    let mut d = boxed(div(), &node.style).flex().flex_col();
    if node.style.width == Len::Auto {
        d = d.flex_none();
        d.style().align_self = Some(gpui::AlignSelf::FlexStart);
    }
    if let Some(&caption) = node.children.iter().find(|&&c| doc.nodes[c].tag() == Some("caption")) {
        d = d.children(block_element(ctx, caption));
    }
    for (r, row_cells) in rows.iter().zip(&cells) {
        let rs = &doc.nodes[*r].style;
        if rs.display == Display::None {
            continue;
        }
        let mut row = div().flex().flex_row().w_full();
        if let Some(bg) = rs.background {
            row = row.bg(color(bg));
        }
        let mut col = 0;
        for &c in row_cells {
            let cs = &doc.nodes[c].style;
            let w: f32 = weights[col..(col + span(c)).min(columns)].iter().sum();
            col += span(c);
            let mut cell = flow(ctx, &doc.nodes[c].children, cs, boxed(div(), cs).flex().flex_col().min_w_0().flex_basis(px(0.)));
            cell.style().flex_grow = Some(w);
            cell.style().flex_shrink = Some(1.0);
            row = row.child(interactive(ctx, c, cell));
        }
        for _ in col..columns {
            let mut filler = div().flex_basis(px(0.));
            filler.style().flex_grow = Some(3.0);
            row = row.child(filler);
        }
        d = d.child(interactive(ctx, *r, row));
    }
    interactive(ctx, ix, d).into_any_element()
}

/// Where the app's static files are: the project's wwwroot, else those of its neighbors (a Blazor Web
/// App's client project uses the server project's).
pub fn web_roots(project: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let own = project.join("wwwroot");
    if own.is_dir() {
        out.push(own);
    }
    if let Some(parent) = project.parent()
        && let Ok(entries) = std::fs::read_dir(parent)
    {
        let mut more: Vec<PathBuf> = entries.flatten().map(|e| e.path().join("wwwroot")).filter(|p| p.is_dir() && !out.contains(p)).collect();
        more.sort();
        out.extend(more);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_convert() {
        let c = color(Rgba::rgb(255, 0, 0));
        assert!((c.h - 0.0).abs() < 0.01 && (c.s - 1.0).abs() < 0.01 && (c.l - 0.5).abs() < 0.01);
    }
}
