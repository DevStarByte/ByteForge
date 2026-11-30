//! A Razor page made into a document for the preview: its markup with the project's components drawn
//! in place (parameters and child content passed down), optionally inside its layout, and every
//! element's style computed from a browser's default stylesheet, the app's stylesheets, the scoped
//! `.razor.css` of each component and `style` attributes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use super::css::{self, Combinator, Compound, Decl, Media, Pseudo, Rgba, Sheet};
use super::{Node, Page, Part};

/// A component file: its parse and its scoped stylesheet.
#[derive(Debug)]
pub struct Unit {
    pub path: PathBuf,
    pub page: Page,
    /// The text of its `.razor.css`.
    pub scoped_css: Option<String>,
}

/// Finds the project's components by name.
pub trait Components {
    fn find(&self, name: &str) -> Option<Rc<Unit>>;
}

impl Components for HashMap<String, Rc<Unit>> {
    fn find(&self, name: &str) -> Option<Rc<Unit>> {
        self.get(name).cloned()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The width of the page, for media queries and `vw`.
    pub width: f32,
    /// Draw the page inside its layout.
    pub layout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Auto,
    Px(f32),
    /// A fraction (0.5 for 50%).
    Pct(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Display {
    None,
    Inline,
    Block,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    ListItem,
    Table,
    TableRowGroup,
    TableRow,
    TableCell,
    Contents,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        matches!(self, Display::Inline | Display::InlineBlock | Display::InlineFlex)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Stretch,
    Start,
    Center,
    End,
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    None,
    Upper,
    Lower,
    Capitalize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub display: Display,
    pub color: Rgba,
    pub font_size: f32,
    pub weight: u16,
    pub italic: bool,
    pub mono: bool,
    /// A multiple of the font size.
    pub line_height: f32,
    pub text_align: TextAlign,
    pub transform: Transform,
    pub nowrap: bool,
    /// `white-space: pre`: line breaks and spaces kept.
    pub pre: bool,
    pub underline: bool,
    pub strike: bool,
    /// `disc`, `decimal`, `none`, …
    pub list_style: String,
    pub visible: bool,
    pub background: Option<Rgba>,
    /// A linear gradient: angle in degrees and its first and last colors.
    pub gradient: Option<(f32, Rgba, Rgba)>,
    /// Top, right, bottom, left.
    pub margin: [Len; 4],
    pub padding: [f32; 4],
    pub border: [f32; 4],
    pub border_color: [Rgba; 4],
    pub radius: f32,
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    pub column: bool,
    pub reverse: bool,
    pub wrap: bool,
    pub justify: Justify,
    pub align_items: Align,
    pub align_self: Option<Align>,
    /// Row gap, column gap.
    pub gap: [f32; 2],
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    pub opacity: f32,
    pub overflow_hidden: bool,
    /// `grid-template-columns` with a count we can tell (`repeat(3, 1fr)`, `1fr 1fr`).
    pub grid_columns: Option<usize>,
    pub shadow: bool,
    /// Custom properties in effect (inherited).
    pub vars: Rc<HashMap<String, String>>,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            display: Display::Inline,
            color: Rgba::rgb(0, 0, 0),
            font_size: 16.0,
            weight: 400,
            italic: false,
            mono: false,
            line_height: 1.2,
            text_align: TextAlign::Left,
            transform: Transform::None,
            nowrap: false,
            pre: false,
            underline: false,
            strike: false,
            list_style: "disc".into(),
            visible: true,
            background: None,
            gradient: None,
            margin: [Len::Px(0.0); 4],
            padding: [0.0; 4],
            border: [0.0; 4],
            border_color: [Rgba::rgb(0, 0, 0); 4],
            radius: 0.0,
            width: Len::Auto,
            height: Len::Auto,
            min_width: Len::Auto,
            min_height: Len::Auto,
            max_width: Len::Auto,
            max_height: Len::Auto,
            column: false,
            reverse: false,
            wrap: false,
            justify: Justify::Start,
            align_items: Align::Stretch,
            align_self: None,
            gap: [0.0; 2],
            grow: 0.0,
            shrink: 1.0,
            basis: Len::Auto,
            opacity: 1.0,
            overflow_hidden: false,
            grid_columns: None,
            shadow: false,
            vars: Rc::default(),
        }
    }
}

impl Style {
    /// A child's starting point: the inherited properties of `parent`, the rest initial.
    fn inherit(parent: &Style) -> Style {
        Style {
            color: parent.color,
            font_size: parent.font_size,
            weight: parent.weight,
            italic: parent.italic,
            mono: parent.mono,
            line_height: parent.line_height,
            text_align: parent.text_align,
            transform: parent.transform,
            nowrap: parent.nowrap,
            pre: parent.pre,
            // Text decorations reach into descendants (they are drawn through them).
            underline: parent.underline,
            strike: parent.strike,
            list_style: parent.list_style.clone(),
            visible: parent.visible,
            vars: parent.vars.clone(),
            ..Style::default()
        }
    }

    /// The element draws a box of its own (padding, a border or a background).
    pub fn has_box(&self) -> bool {
        self.padding.iter().any(|p| *p > 0.0)
            || self.border.iter().any(|b| *b > 0.0)
            || self.background.is_some_and(|b| b.a > 0.0)
            || self.gradient.is_some()
            || self.margin.iter().any(|m| *m != Len::Px(0.0))
            || self.width != Len::Auto
            || self.height != Len::Auto
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Element { tag: String, attrs: Vec<(String, String)> },
    Text(String),
    /// An expression the preview can't evaluate; shown as its code.
    Expr(String),
    /// A control block of the markup (`@if (…)`, `@foreach (…)`); transparent to CSS.
    Block(String),
    /// A component the preview can't draw; shown as a labeled box around its child content.
    Component(String),
}

#[derive(Clone, Debug)]
pub struct DNode {
    pub kind: Kind,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub style: Style,
    /// Index in [`Doc::files`] of the file this came from, and its offset there.
    pub file: usize,
    pub at: usize,
}

impl DNode {
    pub fn tag(&self) -> Option<&str> {
        match &self.kind {
            Kind::Element { tag, .. } => Some(tag),
            _ => None,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        match &self.kind {
            Kind::Element { attrs, .. } => attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct Doc {
    pub nodes: Vec<DNode>,
    /// The `<body>` element; the page is inside it.
    pub body: usize,
    /// What `<PageTitle>` says.
    pub title: Option<String>,
    pub files: Vec<PathBuf>,
    /// The layout the page has (shown or not).
    pub layout: Option<String>,
    /// Components used that the project doesn't have and the preview doesn't know.
    pub unknown: Vec<String>,
}

impl Doc {
    /// The text content under `ix`, for tests and table column widths.
    pub fn text(&self, ix: usize) -> String {
        let mut out = String::new();
        self.collect_text(ix, &mut out);
        out
    }

    fn collect_text(&self, ix: usize, out: &mut String) {
        match &self.nodes[ix].kind {
            Kind::Text(t) => out.push_str(t),
            Kind::Expr(e) => {
                out.push('@');
                out.push_str(e);
            }
            _ => {
                for &c in &self.nodes[ix].children {
                    self.collect_text(c, out);
                }
            }
        }
    }

    /// The first element with `tag`, for tests.
    pub fn find(&self, tag: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.tag() == Some(tag))
    }
}

/// The browser's default styles, the part of them a Razor page relies on.
pub const UA_CSS: &str = r#"
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, dl, dt, dd, pre, blockquote, form, fieldset, legend,
header, footer, main, nav, section, article, aside, figure, figcaption, address, details, summary, hr,
center, hgroup, menu, dialog, search, output { display: block }
head, script, style, template, title, meta, link, base, noscript, datalist, [hidden], input[type=hidden] { display: none }
html { color: #000; font-size: 16px; line-height: normal }
body { margin: 8px }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold }
h2 { font-size: 1.5em; margin: .83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold }
h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.67em 0; font-weight: bold }
h6 { font-size: .67em; margin: 2.33em 0; font-weight: bold }
p, dl, pre, blockquote, figure { margin: 1em 0 }
blockquote, figure { margin-left: 40px; margin-right: 40px }
ul, ol, menu { margin: 1em 0; padding-left: 40px }
ul ul, ol ul, ul ol, ol ol { margin: 0 }
ul { list-style-type: disc }
ol { list-style-type: decimal }
li { display: list-item }
dd { margin-left: 40px }
b, strong, th, dt, legend, summary { font-weight: bold }
i, em, cite, var, dfn, address { font-style: italic }
code, kbd, samp, pre, tt { font-family: monospace }
pre { white-space: pre }
small { font-size: .83em }
sub, sup { font-size: .75em }
big { font-size: 1.2em }
mark { background-color: yellow }
u, ins, a { text-decoration: underline }
s, del, strike { text-decoration: line-through }
a { color: #0000ee }
center { text-align: center }
hr { border-top: 1px solid #8c8c8c; margin: .5em 0 }
fieldset { border: 2px groove #c0c0c0; padding: .35em .75em .625em; margin: 0 2px }
table { display: table; border-color: gray }
thead, tbody, tfoot { display: table-row-group }
tr { display: table-row }
td, th { display: table-cell; padding: 1px }
th { text-align: center }
caption { display: block; text-align: center }
img, svg, canvas, video, iframe, progress, meter { display: inline-block }
button, input, select, textarea { display: inline-block; font-size: 13.333px; font-family: sans-serif }
button, input[type=button], input[type=submit], input[type=reset] { background-color: #efefef; border: 1px solid #767676; border-radius: 3px; padding: 1px 6px; color: #000 }
input, select, textarea { background-color: #fff; border: 1px solid #767676; border-radius: 2px; padding: 1px 2px; color: #000 }
textarea { font-family: monospace }
input[type=checkbox], input[type=radio] { width: 13px; height: 13px; margin: 3px 3px 3px 4px; padding: 0 }
input[type=radio] { border-radius: 50% }
input[type=range] { width: 129px; height: 16px; border: 0; background-color: transparent }
"#;

/// Builds the document of `root` (the previewed file) with `sheets` (the app's stylesheets, in order).
pub fn build(root: &Rc<Unit>, components: &dyn Components, sheets: &[Rc<Sheet>], options: Options) -> Doc {
    let mut b = Builder { components, doc: Doc::default(), stack: Vec::new(), extra_css: String::new() };
    b.doc.files.push(root.path.clone());
    let html = b.push(None, Kind::Element { tag: "html".into(), attrs: Vec::new() }, 0, 0);
    let body = b.push(Some(html), Kind::Element { tag: "body".into(), attrs: Vec::new() }, 0, 0);
    b.doc.body = body;

    let page_scope = Rc::new(Scope { env: root.page.fields.clone(), fragments: HashMap::new(), file: 0 });
    let name = root.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    b.stack.push(name.clone());
    let layout_name = root.page.layout.clone().or_else(|| (root.page.route.is_some() && name != "MainLayout").then(|| "MainLayout".to_owned()));
    let layout = layout_name.as_deref().and_then(|l| components.find(l).map(|u| (l.to_owned(), u)));
    b.doc.layout = layout.as_ref().map(|(n, _)| n.clone());
    match layout.filter(|_| options.layout) {
        Some((lname, unit)) => {
            let body_frag = Fragment { nodes: Rc::new(root.page.nodes.clone()), scope: page_scope };
            b.unit(body, &lname, &unit, Vec::new(), HashMap::from([("Body".to_owned(), body_frag)]), 0);
        }
        None => b.nodes(body, &root.page.nodes, &page_scope),
    }

    // Stylesheets: the browser's, the app's, `<style>` blocks of the markup, then each component's own.
    let media = Media { width: options.width, dark: false };
    let mut global: Vec<Rc<Sheet>> = vec![Rc::new(Sheet::parse(UA_CSS, media))];
    global.extend(sheets.iter().cloned());
    if !b.extra_css.is_empty() {
        global.push(Rc::new(Sheet::parse(&b.extra_css, media)));
    }
    let mut scoped: HashMap<usize, Sheet> = HashMap::new();
    let mut seen = HashSet::new();
    let units: Vec<(usize, PathBuf)> = b.doc.files.iter().cloned().enumerate().collect();
    for (ix, path) in units {
        if !seen.insert(path.clone()) {
            continue;
        }
        let css_path = PathBuf::from(format!("{}.css", path.display()));
        let text = if ix == 0 { root.scoped_css.clone() } else { None }.or_else(|| {
            let stem = path.file_stem()?.to_string_lossy().into_owned();
            components.find(&stem).filter(|u| u.path == path).and_then(|u| u.scoped_css.clone())
        });
        let text = text.or_else(|| std::fs::read_to_string(&css_path).ok());
        if let Some(text) = text {
            scoped.insert(ix, Sheet::parse(&text, media));
        }
    }
    let mut doc = b.doc;
    compute_styles(&mut doc, &global, &scoped, options.width);
    doc
}

#[derive(Clone)]
struct Fragment {
    nodes: Rc<Vec<Node>>,
    scope: Rc<Scope>,
}

struct Scope {
    env: HashMap<String, String>,
    fragments: HashMap<String, Fragment>,
    /// The file the markup comes from (index into the document's files).
    file: usize,
}

struct Builder<'a> {
    components: &'a dyn Components,
    doc: Doc,
    /// Components being expanded (a component that uses itself stops here).
    stack: Vec<String>,
    extra_css: String,
}

/// Components ByteForge draws as the HTML they render.
fn builtin_html(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match name {
        "NavLink" => ("a", None),
        "EditForm" => ("form", None),
        "InputText" => ("input", Some("text")),
        "InputNumber" => ("input", Some("number")),
        "InputDate" => ("input", Some("date")),
        "InputTextArea" => ("textarea", None),
        "InputCheckbox" => ("input", Some("checkbox")),
        "InputSelect" => ("select", None),
        "InputRadio" => ("input", Some("radio")),
        "InputFile" => ("input", Some("file")),
        _ => return None,
    })
}

/// Components that render nothing visible.
const INVISIBLE: &[&str] = &[
    "HeadContent",
    "HeadOutlet",
    "DataAnnotationsValidator",
    "ValidationMessage",
    "ValidationSummary",
    "FocusOnNavigate",
    "SectionOutlet",
    "ImportMap",
    "ResourcePreloader",
    "NavigationLock",
    "ReconnectModal",
];

/// Components that only pass their content through.
const TRANSPARENT: &[&str] =
    &["CascadingValue", "CascadingAuthenticationState", "ErrorBoundary", "AuthorizeView", "Router", "LayoutView", "Virtualize", "SectionContent", "InputRadioGroup", "Found", "RouteView", "Microsoft.AspNetCore.Components.Routing.Router"];

impl Builder<'_> {
    fn push(&mut self, parent: Option<usize>, kind: Kind, file: usize, at: usize) -> usize {
        let ix = self.doc.nodes.len();
        self.doc.nodes.push(DNode { kind, parent, children: Vec::new(), style: Style::default(), file, at });
        if let Some(p) = parent {
            self.doc.nodes[p].children.push(ix);
        }
        ix
    }

    fn nodes(&mut self, parent: usize, nodes: &[Node], scope: &Rc<Scope>) {
        for node in nodes {
            self.node(parent, node, scope);
        }
    }

    fn node(&mut self, parent: usize, node: &Node, scope: &Rc<Scope>) {
        match node {
            Node::Text(t) => {
                self.push(Some(parent), Kind::Text(t.clone()), scope.file, 0);
            }
            Node::Expr { code, at } => {
                let key = code.trim().trim_start_matches("this.");
                if let Some(frag) = scope.fragments.get(key).cloned() {
                    self.nodes(parent, &frag.nodes, &frag.scope);
                    return;
                }
                let kind = match value_of(code, &scope.env) {
                    Some(v) => Kind::Text(v),
                    None => Kind::Expr(code.clone()),
                };
                self.push(Some(parent), kind, scope.file, *at);
            }
            Node::Block { label, children, at } => {
                let ix = self.push(Some(parent), Kind::Block(label.clone()), scope.file, *at);
                self.nodes(ix, children, scope);
            }
            Node::Element(el) => {
                if el.is_component() {
                    self.component(parent, el, scope);
                    return;
                }
                let tag = el.tag.to_ascii_lowercase();
                match tag.as_str() {
                    // A whole document (App.razor): its body's content is the page.
                    "html" | "body" => return self.nodes(parent, &el.children, scope),
                    "head" => {
                        for child in &el.children {
                            if let Node::Element(e) = child
                                && e.tag.eq_ignore_ascii_case("style")
                            {
                                self.collect_style(e);
                            }
                        }
                        return;
                    }
                    "style" => return self.collect_style(el),
                    "title" => {
                        self.doc.title = Some(plain_text(&el.children, &scope.env));
                        return;
                    }
                    _ => {}
                }
                let attrs = html_attrs(&el.attrs, &scope.env, None);
                let ix = self.push(Some(parent), Kind::Element { tag, attrs }, scope.file, el.at);
                self.nodes(ix, &el.children, scope);
            }
        }
    }

    fn collect_style(&mut self, el: &super::Element) {
        for c in &el.children {
            if let Node::Text(t) = c {
                self.extra_css.push_str(t);
                self.extra_css.push('\n');
            }
        }
    }

    fn component(&mut self, parent: usize, el: &super::Element, scope: &Rc<Scope>) {
        let name = el.tag.rsplit('.').next().unwrap_or(&el.tag).to_owned();
        if name == "PageTitle" {
            self.doc.title = Some(plain_text(&el.children, &scope.env));
            return;
        }
        if INVISIBLE.contains(&name.as_str()) {
            return;
        }
        if let Some((tag, input_type)) = builtin_html(&name) {
            let attrs = html_attrs(&el.attrs, &scope.env, input_type);
            let ix = self.push(Some(parent), Kind::Element { tag: tag.into(), attrs }, scope.file, el.at);
            self.nodes(ix, &el.children, scope);
            return;
        }
        if name == "QuickGrid" {
            return self.quick_grid(parent, el, scope);
        }
        // The project's own component (unless it is being drawn already: no endless recursion).
        if !self.stack.contains(&name)
            && self.stack.len() < 12
            && let Some(unit) = self.components.find(&name)
        {
            let used = exprs_used(&unit.page.nodes);
            let mut fragments = HashMap::new();
            let mut rest = Vec::new();
            for child in &el.children {
                match child {
                    Node::Element(c) if c.is_component() && used.contains(&c.tag) => {
                        fragments.insert(c.tag.clone(), Fragment { nodes: Rc::new(c.children.clone()), scope: scope.clone() });
                    }
                    other => rest.push(other.clone()),
                }
            }
            if !fragments.contains_key("ChildContent") && rest.iter().any(|n| !matches!(n, Node::Text(t) if t.trim().is_empty())) {
                fragments.insert("ChildContent".into(), Fragment { nodes: Rc::new(rest), scope: scope.clone() });
            }
            let params: Vec<(String, String)> = el
                .attrs
                .iter()
                .filter(|a| !a.name.starts_with('@'))
                .filter_map(|a| {
                    let v = match &a.value {
                        // `Count="5"` and `Title="@title"` alike: a lone expression is evaluated.
                        Some(parts) => match parts.as_slice() {
                            [Part::Expr(e)] => value_of(e, &scope.env)?,
                            [Part::Text(t)] if !t.starts_with('"') => t.clone(),
                            parts => join_parts(parts, &scope.env)?,
                        },
                        None => "True".into(),
                    };
                    Some((a.name.clone(), v))
                })
                .collect();
            self.unit(parent, &name, &unit, params, fragments, el.at);
            return;
        }
        // Content-only and wrapper components: their content as-is.
        let transparent = TRANSPARENT.contains(&name.as_str()) || el.tag.contains("Router");
        if transparent {
            for child in &el.children {
                match child {
                    // `<Authorized>`, `<NotAuthorized>`, `<ChildContent>`: labeled like a control block.
                    Node::Element(c) if c.is_component() && self.components.find(&c.tag).is_none() && builtin_html(&c.tag).is_none() && !INVISIBLE.contains(&c.tag.as_str()) && !TRANSPARENT.contains(&c.tag.as_str()) && c.tag != "PageTitle" => {
                        let ix = self.push(Some(parent), Kind::Block(c.tag.clone()), scope.file, c.at);
                        self.nodes(ix, &c.children, scope);
                    }
                    other => self.node(parent, other, scope),
                }
            }
            return;
        }
        // Infrastructure a library adds to a layout (toast providers, portal hosts) draws nothing there.
        let empty = el.children.iter().all(|n| matches!(n, Node::Text(t) if t.trim().is_empty()));
        if empty && ["Provider", "Host", "Outlet", "Container", "Scripts", "Styles", "Initializer"].iter().any(|s| name.ends_with(s)) {
            return;
        }
        if !self.doc.unknown.contains(&name) {
            self.doc.unknown.push(name.clone());
        }
        let ix = self.push(Some(parent), Kind::Component(name), scope.file, el.at);
        self.nodes(ix, &el.children, scope);
    }

    /// Draws `unit` (a component or a layout) under `parent`.
    fn unit(&mut self, parent: usize, name: &str, unit: &Rc<Unit>, params: Vec<(String, String)>, fragments: HashMap<String, Fragment>, _at: usize) {
        let file = match self.doc.files.iter().position(|f| *f == unit.path) {
            Some(f) => f,
            None => {
                self.doc.files.push(unit.path.clone());
                self.doc.files.len() - 1
            }
        };
        let mut env = unit.page.fields.clone();
        env.extend(params);
        let scope = Rc::new(Scope { env, fragments, file });
        self.stack.push(name.to_owned());
        // A layout's own layout (a nested layout) wraps it in turn.
        self.nodes(parent, &unit.page.nodes, &scope);
        self.stack.pop();
    }

    /// `<QuickGrid>`: a table with a header of its columns' titles.
    fn quick_grid(&mut self, parent: usize, el: &super::Element, scope: &Rc<Scope>) {
        let attrs = html_attrs(&el.attrs, &scope.env, None);
        let table = self.push(Some(parent), Kind::Element { tag: "table".into(), attrs }, scope.file, el.at);
        let thead = self.push(Some(table), Kind::Element { tag: "thead".into(), attrs: Vec::new() }, scope.file, el.at);
        let tr = self.push(Some(thead), Kind::Element { tag: "tr".into(), attrs: Vec::new() }, scope.file, el.at);
        let tbody = self.push(Some(table), Kind::Element { tag: "tbody".into(), attrs: Vec::new() }, scope.file, el.at);
        let row = self.push(Some(tbody), Kind::Element { tag: "tr".into(), attrs: Vec::new() }, scope.file, el.at);
        for child in &el.children {
            let Node::Element(c) = child else { continue };
            if !c.tag.ends_with("Column") {
                continue;
            }
            let attr = |n: &str| c.attrs.iter().find(|a| a.name == n).and_then(|a| a.value.as_ref()).and_then(|v| join_parts(v, &scope.env).or_else(|| match v.as_slice() {
                [Part::Expr(e)] => Some(e.clone()),
                _ => None,
            }));
            let title = attr("Title").or_else(|| attr("Property").map(|p| p.rsplit('.').next().unwrap_or(&p).trim_end_matches(')').to_owned())).unwrap_or_default();
            let th = self.push(Some(tr), Kind::Element { tag: "th".into(), attrs: Vec::new() }, scope.file, c.at);
            self.push(Some(th), Kind::Text(title), scope.file, c.at);
            let td = self.push(Some(row), Kind::Element { tag: "td".into(), attrs: Vec::new() }, scope.file, c.at);
            let content = attr("Property").map(|p| p.split("=>").nth(1).unwrap_or(&p).trim().to_owned()).unwrap_or_else(|| "…".into());
            self.push(Some(td), Kind::Expr(content), scope.file, c.at);
        }
    }
}

/// The expressions a component's markup uses (the names of the fragments it takes).
fn exprs_used(nodes: &[Node]) -> HashSet<String> {
    let mut out = HashSet::new();
    fn walk(nodes: &[Node], out: &mut HashSet<String>) {
        for n in nodes {
            match n {
                Node::Expr { code, .. } => {
                    out.insert(code.trim().trim_start_matches("this.").to_owned());
                }
                Node::Element(e) => walk(&e.children, out),
                Node::Block { children, .. } => walk(children, out),
                Node::Text(_) => {}
            }
        }
    }
    walk(nodes, &mut out);
    out
}

fn plain_text(nodes: &[Node], env: &HashMap<String, String>) -> String {
    let mut out = String::new();
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Expr { code, .. } => out.push_str(&value_of(code, env).unwrap_or_else(|| format!("@{code}"))),
            Node::Element(e) => out.push_str(&plain_text(&e.children, env)),
            Node::Block { children, .. } => out.push_str(&plain_text(children, env)),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn join_parts(parts: &[Part], env: &HashMap<String, String>) -> Option<String> {
    let mut out = String::new();
    for p in parts {
        match p {
            Part::Text(t) => out.push_str(t),
            Part::Expr(e) => out.push_str(&value_of(e, env)?),
        }
    }
    Some(out)
}

/// The HTML attributes of an element: Razor's own (`@onclick`, `@ref`) left out, `@bind` as the value,
/// expressions evaluated where possible (else dropped).
fn html_attrs(attrs: &[super::Attr], env: &HashMap<String, String>, input_type: Option<&str>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let set = |out: &mut Vec<(String, String)>, name: String, value: String| match out.iter_mut().find(|(n, _)| *n == name) {
        Some(slot) => slot.1 = value,
        None => out.push((name, value)),
    };
    if let Some(t) = input_type {
        set(&mut out, "type".into(), t.into());
    }
    for a in attrs {
        let lower = a.name.to_ascii_lowercase();
        let value = || -> String {
            match &a.value {
                None => String::new(),
                Some(parts) => parts
                    .iter()
                    .map(|p| match p {
                        Part::Text(t) => t.clone(),
                        Part::Expr(e) => value_of(e, env).unwrap_or_default(),
                    })
                    .collect(),
            }
        };
        if lower == "@bind" || lower == "@bind-value" || (lower == "value" && input_type.is_some()) {
            let code = match a.value.as_deref() {
                Some([Part::Text(t)]) if lower.starts_with('@') => value_of(t, env),
                Some([Part::Expr(e)]) => value_of(e, env),
                Some(parts) => join_parts(parts, env),
                None => None,
            };
            if let Some(v) = code {
                let is_box = out.iter().any(|(n, v)| n == "type" && (v == "checkbox" || v == "radio"));
                if is_box {
                    if v.eq_ignore_ascii_case("true") {
                        set(&mut out, "checked".into(), String::new());
                    }
                } else {
                    set(&mut out, "value".into(), v);
                }
            }
            continue;
        }
        if lower.starts_with('@') {
            continue;
        }
        // Components' parameters that aren't HTML attributes.
        if input_type.is_some() && matches!(lower.as_str(), "valueexpression" | "valuechanged") {
            continue;
        }
        if lower == "match" && input_type.is_none() {
            continue;
        }
        if lower == "checked" && a.value.is_some() && !value().eq_ignore_ascii_case("true") && !value().eq_ignore_ascii_case("checked") && !value().is_empty() {
            continue;
        }
        set(&mut out, lower, value());
    }
    out
}

/// The value of a C# expression, when it's one the preview can know: a field with a literal value, a
/// parameter, a literal, `nameof(x)`, an interpolated string of those, `a ?? b`.
pub fn value_of(code: &str, env: &HashMap<String, String>) -> Option<String> {
    let code = code.trim();
    let code = code.strip_prefix("this.").unwrap_or(code);
    if let Some(v) = env.get(code) {
        return Some(v.clone());
    }
    if let Some(rest) = code.strip_prefix('$').filter(|r| r.starts_with('"') && r.ends_with('"') && r.len() >= 2) {
        let inner = &rest[1..rest.len() - 1];
        let mut out = String::new();
        let mut chars = inner.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '{' if chars.peek().map(|p| p.1) == Some('{') => {
                    chars.next();
                    out.push('{');
                }
                '}' if chars.peek().map(|p| p.1) == Some('}') => {
                    chars.next();
                    out.push('}');
                }
                '{' => {
                    let end = inner[i..].find('}')? + i;
                    let hole = inner[i + 1..end].split(':').next().unwrap_or("");
                    out.push_str(&value_of(hole, env)?);
                    while chars.peek().is_some_and(|p| p.0 <= end) {
                        chars.next();
                    }
                }
                c => out.push(c),
            }
        }
        return Some(out);
    }
    if code.len() >= 2 && code.starts_with('"') && code.ends_with('"') && !code[1..code.len() - 1].contains('"') {
        return Some(code[1..code.len() - 1].replace("\\n", "\n"));
    }
    if let Some(inner) = code.strip_prefix("nameof(").and_then(|r| r.strip_suffix(')')) {
        return Some(inner.rsplit('.').next().unwrap_or(inner).trim().to_owned());
    }
    if let Some((a, b)) = code.split_once("??") {
        return value_of(a, env).or_else(|| value_of(b, env));
    }
    if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit() || c == '.') && code.chars().any(|c| c.is_ascii_digit()) {
        return Some(code.to_owned());
    }
    match code {
        "true" => Some("True".into()),
        "false" => Some("False".into()),
        _ => None,
    }
}

// ---- The cascade ----

struct Tree {
    /// For each node: its parent element (control blocks and component boxes are skipped).
    parent: Vec<Option<usize>>,
    prev: Vec<Option<usize>>,
    next: Vec<Option<usize>>,
    classes: Vec<Vec<String>>,
}

fn element_children(doc: &Doc, ix: usize, out: &mut Vec<usize>) {
    for &c in &doc.nodes[ix].children {
        match doc.nodes[c].kind {
            Kind::Element { .. } => out.push(c),
            Kind::Block(_) | Kind::Component(_) => element_children(doc, c, out),
            _ => {}
        }
    }
}

fn tree(doc: &Doc) -> Tree {
    let n = doc.nodes.len();
    let mut t = Tree { parent: vec![None; n], prev: vec![None; n], next: vec![None; n], classes: vec![Vec::new(); n] };
    for (ix, node) in doc.nodes.iter().enumerate() {
        if let Kind::Element { .. } = node.kind {
            t.classes[ix] = node.attr("class").map(|c| c.split_whitespace().map(str::to_owned).collect()).unwrap_or_default();
            let mut kids = Vec::new();
            element_children(doc, ix, &mut kids);
            for (k, &c) in kids.iter().enumerate() {
                t.parent[c] = Some(ix);
                t.prev[c] = k.checked_sub(1).map(|p| kids[p]);
                t.next[c] = kids.get(k + 1).copied();
            }
        }
    }
    t
}

fn compound_matches(doc: &Doc, t: &Tree, c: &Compound, ix: usize) -> bool {
    let node = &doc.nodes[ix];
    let Kind::Element { tag, attrs } = &node.kind else { return false };
    if let Some(want) = &c.tag
        && want != tag
    {
        return false;
    }
    if let Some(id) = &c.id
        && node.attr("id") != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.iter().all(|cl| t.classes[ix].contains(cl)) {
        return false;
    }
    for a in &c.attrs {
        let Some((_, v)) = attrs.iter().find(|(n, _)| *n == a.name) else { return false };
        if let Some((op, want)) = &a.test {
            let ok = match op.as_str() {
                "=" => v.eq_ignore_ascii_case(want),
                "~=" => v.split_whitespace().any(|w| w == want),
                "^=" => v.starts_with(want.as_str()),
                "$=" => v.ends_with(want.as_str()),
                "*=" => v.contains(want.as_str()),
                "|=" => v == want || v.starts_with(&format!("{want}-")),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
    }
    for p in &c.pseudo {
        let ok = match p {
            Pseudo::FirstChild => t.prev[ix].is_none() && t.parent[ix].is_some(),
            Pseudo::LastChild => t.next[ix].is_none() && t.parent[ix].is_some(),
            Pseudo::OnlyChild => t.prev[ix].is_none() && t.next[ix].is_none() && t.parent[ix].is_some(),
            Pseudo::Root => ix == 0,
            Pseudo::Empty => node.children.iter().all(|&c| matches!(&doc.nodes[c].kind, Kind::Text(s) if s.is_empty())),
            Pseudo::Checked => node.attr("checked").is_some() || node.attr("selected").is_some(),
            Pseudo::Disabled => node.attr("disabled").is_some(),
            Pseudo::Not(list) => !list.iter().any(|inner| compound_matches(doc, t, inner, ix)),
            Pseudo::Never => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

fn selector_matches(doc: &Doc, t: &Tree, parts: &[(Combinator, Compound)], k: usize, ix: usize) -> bool {
    if !compound_matches(doc, t, &parts[k].1, ix) {
        return false;
    }
    if k == 0 {
        return true;
    }
    match parts[k].0 {
        Combinator::Child => t.parent[ix].is_some_and(|p| selector_matches(doc, t, parts, k - 1, p)),
        Combinator::Descendant => {
            let mut a = t.parent[ix];
            while let Some(p) = a {
                if selector_matches(doc, t, parts, k - 1, p) {
                    return true;
                }
                a = t.parent[p];
            }
            false
        }
        Combinator::Adjacent => t.prev[ix].is_some_and(|s| selector_matches(doc, t, parts, k - 1, s)),
        Combinator::Sibling => {
            let mut a = t.prev[ix];
            while let Some(s) = a {
                if selector_matches(doc, t, parts, k - 1, s) {
                    return true;
                }
                a = t.prev[s];
            }
            false
        }
    }
}

/// A declaration's place in the cascade: important, origin (browser, app, `style`), specificity, sheet, order.
type Priority = (bool, u8, (u32, u32, u32), usize, usize);

fn compute_styles(doc: &mut Doc, global: &[Rc<Sheet>], scoped: &HashMap<usize, Sheet>, viewport: f32) {
    let t = tree(doc);
    for ix in 0..doc.nodes.len() {
        let parent_style = match doc.nodes[ix].parent {
            Some(p) => doc.nodes[p].style.clone(),
            None => Style::default(),
        };
        let node = &doc.nodes[ix];
        let style = match &node.kind {
            Kind::Element { tag, .. } => {
                // (important, origin, specificity, sheet, order) — sorted, the last one wins.
                let mut matched: Vec<(Priority, &Decl)> = Vec::new();
                let id = node.attr("id");
                for (sheet_ix, sheet) in global.iter().enumerate() {
                    let origin = if sheet_ix == 0 { 0 } else { 1 };
                    for rule in sheet.candidates(tag, id, &t.classes[ix]) {
                        if selector_matches(doc, &t, &rule.selector.parts, rule.selector.parts.len() - 1, ix) {
                            for d in rule.decls.iter() {
                                matched.push(((d.important, origin, rule.selector.specificity, sheet_ix, rule.order), d));
                            }
                        }
                    }
                }
                for (&file, sheet) in scoped {
                    for rule in sheet.candidates(tag, id, &t.classes[ix]) {
                        // Scoped rules reach only the component's own elements (or, with ::deep, all below).
                        if (rule.selector.deep || node.file == file) && selector_matches(doc, &t, &rule.selector.parts, rule.selector.parts.len() - 1, ix) {
                            for d in rule.decls.iter() {
                                matched.push(((d.important, 1, rule.selector.specificity, global.len() + file, rule.order), d));
                            }
                        }
                    }
                }
                let inline: Vec<Decl> = node.attr("style").map(css::parse_decls).unwrap_or_default();
                for d in &inline {
                    matched.push(((d.important, 2, (0, 0, 0), 0, 0), d));
                }
                matched.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let mut style = Style::inherit(&parent_style);
                if node.attr("hidden").is_some() {
                    style.display = Display::None;
                }
                cascade(&mut style, &parent_style, &matched.iter().map(|(_, d)| *d).collect::<Vec<_>>(), viewport);
                style
            }
            Kind::Block(_) | Kind::Component(_) => Style { display: Display::Block, ..Style::inherit(&parent_style) },
            Kind::Text(_) | Kind::Expr(_) => Style::inherit(&parent_style),
        };
        doc.nodes[ix].style = style;
    }
}

/// Applies the matched declarations (in cascade order) to `style`.
fn cascade(style: &mut Style, parent: &Style, decls: &[&Decl], viewport: f32) {
    // Custom properties first: other values refer to them.
    if decls.iter().any(|d| d.name.starts_with("--")) {
        let mut vars = (*parent.vars).clone();
        for d in decls.iter().filter(|d| d.name.starts_with("--")) {
            if let Some(v) = css::substitute_vars(&d.value, &vars) {
                vars.insert(d.name.clone(), v);
            }
        }
        style.vars = Rc::new(vars);
    }
    let mut values: Vec<(String, String)> = Vec::new();
    for d in decls.iter().filter(|d| !d.name.starts_with("--")) {
        let Some(value) = css::substitute_vars(&d.value, &style.vars) else { continue };
        for (name, v) in expand(&d.name, value.trim()) {
            match values.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = v,
                None => values.push((name, v)),
            }
        }
    }
    // The font size first (em lengths depend on it), then the color (currentColor).
    if let Some((_, v)) = values.iter().find(|(n, _)| n == "font-size") {
        apply(style, parent, "font-size", v, viewport);
    }
    if let Some((_, v)) = values.iter().find(|(n, _)| n == "color") {
        apply(style, parent, "color", v, viewport);
    }
    // Borders default to the text color.
    style.border_color = [style.color; 4];
    let mut styles = ["none"; 4];
    for (name, v) in &values {
        if name != "font-size" && name != "color" {
            if let Some(side) = ["top", "right", "bottom", "left"].iter().position(|s| *name == format!("border-{s}-style")) {
                styles[side] = if v.trim() == "none" || v.trim() == "hidden" { "none" } else { "solid" };
                continue;
            }
            apply(style, parent, name, v, viewport);
        }
    }
    for (side, s) in styles.iter().enumerate() {
        if *s == "none" {
            style.border[side] = 0.0;
        }
    }
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// Four values from one to four (`1px 2px` = top/bottom 1px, left/right 2px).
fn four(v: &str) -> Option<[String; 4]> {
    let t = css::tokens(v);
    let s = |i: usize| t[i].to_owned();
    Some(match t.len() {
        1 => [s(0), s(0), s(0), s(0)],
        2 => [s(0), s(1), s(0), s(1)],
        3 => [s(0), s(1), s(2), s(1)],
        4 => [s(0), s(1), s(2), s(3)],
        _ => return None,
    })
}

fn is_border_style(t: &str) -> bool {
    matches!(t, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset")
}

/// Longhands of a declaration.
fn expand(name: &str, v: &str) -> Vec<(String, String)> {
    let per_side = |prefix: &str, suffix: &str, vals: [String; 4]| -> Vec<(String, String)> {
        SIDES.iter().zip(vals).map(|(s, v)| (format!("{prefix}-{s}{suffix}"), v)).collect()
    };
    match name {
        "margin" | "padding" => four(v).map(|vals| per_side(name, "", vals)).unwrap_or_default(),
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" => {
            let base = name.rsplit_once('-').map(|(b, _)| b).unwrap_or(name);
            let t = css::tokens(v);
            let (a, b) = match t.as_slice() {
                [a] => (a.to_string(), a.to_string()),
                [a, b, ..] => (a.to_string(), b.to_string()),
                _ => return Vec::new(),
            };
            if name.ends_with("inline") {
                vec![(format!("{base}-left"), a), (format!("{base}-right"), b)]
            } else {
                vec![(format!("{base}-top"), a), (format!("{base}-bottom"), b)]
            }
        }
        "margin-inline-start" | "padding-inline-start" => vec![(name.replace("inline-start", "left"), v.into())],
        "margin-inline-end" | "padding-inline-end" => vec![(name.replace("inline-end", "right"), v.into())],
        "margin-block-start" | "padding-block-start" => vec![(name.replace("block-start", "top"), v.into())],
        "margin-block-end" | "padding-block-end" => vec![(name.replace("block-end", "bottom"), v.into())],
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides: Vec<&str> = if name == "border" { SIDES.to_vec() } else { vec![&name[7..]] };
            let (mut width, mut style, mut color) = ("medium".to_owned(), "none".to_owned(), "currentcolor".to_owned());
            for tok in css::tokens(v) {
                if is_border_style(tok) {
                    style = tok.into();
                } else if tok.starts_with(|c: char| c.is_ascii_digit() || c == '.') || matches!(tok, "thin" | "medium" | "thick") || tok.starts_with("calc(") {
                    width = tok.into();
                } else {
                    color = tok.into();
                }
            }
            let mut out = Vec::new();
            for s in sides {
                out.push((format!("border-{s}-width"), width.clone()));
                out.push((format!("border-{s}-style"), style.clone()));
                out.push((format!("border-{s}-color"), color.clone()));
            }
            out
        }
        "border-width" | "border-style" | "border-color" => {
            let suffix = &name[6..];
            four(v).map(|vals| per_side("border", suffix, vals)).unwrap_or_default()
        }
        "border-inline" | "border-block" => Vec::new(),
        "background" => {
            if v == "none" || v == "transparent" {
                return vec![("background-color".into(), "transparent".into()), ("background-image".into(), "none".into())];
            }
            let mut out = vec![("background-color".into(), "transparent".into())];
            if v.contains("gradient(") {
                out.push(("background-image".into(), v.into()));
            }
            if let Some(color) = css::tokens(v).into_iter().rev().find(|t| !t.contains("gradient(") && !t.starts_with("url(") && css::parse_color(t, Rgba::TRANSPARENT).is_some()) {
                out[0].1 = color.into();
            }
            out
        }
        "flex" => {
            let t = css::tokens(v);
            let (g, s, b) = match t.as_slice() {
                ["none"] => ("0", "0", "auto"),
                ["auto"] => ("1", "1", "auto"),
                ["initial"] => ("0", "1", "auto"),
                [g] if g.parse::<f32>().is_ok() => (*g, "1", "0%"),
                [b] => ("1", "1", *b),
                [g, s] if s.parse::<f32>().is_ok() => (*g, *s, "0%"),
                [g, b] => (*g, "1", *b),
                [g, s, b, ..] => (*g, *s, *b),
                [] => return Vec::new(),
            };
            vec![("flex-grow".into(), g.into()), ("flex-shrink".into(), s.into()), ("flex-basis".into(), b.into())]
        }
        "flex-flow" => css::tokens(v)
            .into_iter()
            .map(|t| if t.contains("wrap") { ("flex-wrap".to_owned(), t.to_owned()) } else { ("flex-direction".to_owned(), t.to_owned()) })
            .collect(),
        "gap" | "grid-gap" => {
            let t = css::tokens(v);
            match t.as_slice() {
                [a] => vec![("row-gap".into(), a.to_string()), ("column-gap".into(), a.to_string())],
                [a, b, ..] => vec![("row-gap".into(), a.to_string()), ("column-gap".into(), b.to_string())],
                _ => Vec::new(),
            }
        }
        "grid-gap-row" => vec![("row-gap".into(), v.into())],
        "text-decoration" => vec![("text-decoration-line".into(), v.into())],
        "list-style" => css::tokens(v)
            .into_iter()
            .find(|t| !t.starts_with("url(") && !matches!(*t, "inside" | "outside"))
            .map(|t| vec![("list-style-type".to_owned(), t.to_owned())])
            .unwrap_or_default(),
        "overflow" => vec![("overflow-x".into(), v.into())],
        "font" => {
            let mut out = Vec::new();
            let t = css::tokens(v);
            for (i, tok) in t.iter().enumerate() {
                if matches!(*tok, "italic" | "oblique") {
                    out.push(("font-style".into(), "italic".into()));
                } else if matches!(*tok, "bold" | "bolder" | "lighter") || tok.parse::<u16>().is_ok_and(|w| w >= 100 && w % 100 == 0) {
                    out.push(("font-weight".into(), tok.to_string()));
                } else if tok.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
                    let (size, lh) = tok.split_once('/').unwrap_or((tok, ""));
                    out.push(("font-size".into(), size.into()));
                    if !lh.is_empty() {
                        out.push(("line-height".into(), lh.into()));
                    }
                    out.push(("font-family".into(), t[i + 1..].join(" ")));
                    break;
                }
            }
            out
        }
        "border-radius" => vec![("border-radius".into(), css::tokens(v).first().map(|s| s.to_string()).unwrap_or_default())],
        "border-top-left-radius" | "border-top-right-radius" | "border-bottom-left-radius" | "border-bottom-right-radius" => vec![("border-radius-corner".into(), v.into())],
        "place-items" => vec![("align-items".into(), css::tokens(v).first().map(|s| s.to_string()).unwrap_or_default())],
        _ => vec![(name.to_owned(), v.to_owned())],
    }
}

fn parse_len(v: &str, style: &Style, viewport: f32) -> Option<Len> {
    let v = v.trim();
    if v == "auto" || v == "none" || v == "fit-content" || v == "max-content" || v == "min-content" {
        return Some(Len::Auto);
    }
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|p| Len::Pct(p / 100.0));
    }
    if let Some(inner) = v.strip_prefix("calc(").and_then(|r| r.strip_suffix(')'))
        && inner.contains('%')
    {
        // `calc(100% - 2rem)` and the like: the percentage alone is close enough.
        let pct = inner.split_whitespace().find(|t| t.ends_with('%'))?;
        return parse_len(pct, style, viewport);
    }
    css::length_px(v, style.font_size, 16.0, viewport).map(Len::Px)
}

fn px_of(v: &str, style: &Style, viewport: f32) -> Option<f32> {
    match parse_len(v, style, viewport)? {
        Len::Px(p) => Some(p),
        _ => None,
    }
}

fn border_width(v: &str, style: &Style, viewport: f32) -> Option<f32> {
    match v.trim() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        v => px_of(v, style, viewport),
    }
}

/// Applies one longhand declaration.
fn apply(style: &mut Style, parent: &Style, name: &str, v: &str, viewport: f32) {
    let v = v.trim();
    let lower = v.to_ascii_lowercase();
    let inherit = lower == "inherit";
    macro_rules! set {
        ($field:ident, $value:expr) => {
            if inherit {
                style.$field = parent.$field.clone();
            } else if let Some(x) = $value {
                style.$field = x;
            }
        };
    }
    let side = |n: &str, prefix: &str| -> Option<usize> { SIDES.iter().position(|s| n == format!("{prefix}-{s}")) };
    if let Some(i) = side(name, "margin") {
        if inherit {
            style.margin[i] = parent.margin[i];
        } else if let Some(l) = parse_len(v, style, viewport) {
            style.margin[i] = match l {
                Len::Pct(p) => Len::Px(p * viewport),
                other => other,
            };
        }
        return;
    }
    if let Some(i) = side(name, "padding") {
        if let Some(p) = px_of(v, style, viewport).or_else(|| match parse_len(v, style, viewport) {
            Some(Len::Pct(p)) => Some(p * viewport * 0.5),
            _ => None,
        }) {
            style.padding[i] = p.max(0.0);
        }
        return;
    }
    if let Some(i) = SIDES.iter().position(|s| name == format!("border-{s}-width")) {
        if let Some(w) = border_width(v, style, viewport) {
            style.border[i] = w.max(0.0);
        }
        return;
    }
    if let Some(i) = SIDES.iter().position(|s| name == format!("border-{s}-color")) {
        if inherit {
            style.border_color[i] = parent.border_color[i];
        } else if let Some(c) = css::parse_color(v, style.color) {
            style.border_color[i] = c;
        }
        return;
    }
    match name {
        "display" => {
            let first = lower.split_whitespace().next().unwrap_or("");
            let d = match first {
                "none" => Some(Display::None),
                "block" | "flow-root" => Some(Display::Block),
                "inline" => Some(if lower.contains("flex") { Display::InlineFlex } else { Display::Inline }),
                "inline-block" | "inline-grid" | "inline-table" => Some(Display::InlineBlock),
                "flex" => Some(Display::Flex),
                "inline-flex" => Some(Display::InlineFlex),
                "grid" => Some(Display::Grid),
                "list-item" => Some(Display::ListItem),
                "table" => Some(Display::Table),
                "table-row-group" | "table-header-group" | "table-footer-group" => Some(Display::TableRowGroup),
                "table-row" => Some(Display::TableRow),
                "table-cell" => Some(Display::TableCell),
                "contents" => Some(Display::Contents),
                "table-caption" => Some(Display::Block),
                _ => None,
            };
            set!(display, d);
        }
        "color" => set!(color, css::parse_color(v, parent.color)),
        "background-color" => {
            if inherit {
                style.background = parent.background;
            } else if let Some(c) = css::parse_color(v, style.color) {
                style.background = (c.a > 0.0).then_some(c);
            }
        }
        "background-image" => {
            style.gradient = gradient(v, style.color);
        }
        "font-size" => {
            let size = match lower.as_str() {
                "xx-small" => Some(9.0),
                "x-small" => Some(10.0),
                "small" => Some(13.0),
                "medium" => Some(16.0),
                "large" => Some(18.0),
                "x-large" => Some(24.0),
                "xx-large" => Some(32.0),
                "smaller" => Some(parent.font_size * 0.83),
                "larger" => Some(parent.font_size * 1.2),
                _ => {
                    if let Some(p) = lower.strip_suffix('%') {
                        p.parse::<f32>().ok().map(|p| p / 100.0 * parent.font_size)
                    } else {
                        css::length_px(v, parent.font_size, 16.0, viewport)
                    }
                }
            };
            set!(font_size, size.filter(|s| *s > 0.0));
        }
        "font-weight" => {
            let w = match lower.as_str() {
                "normal" => Some(400),
                "bold" => Some(700),
                "bolder" => Some(if parent.weight >= 600 { 900 } else { 700 }),
                "lighter" => Some(if parent.weight > 500 { 400 } else { 100 }),
                n => n.parse::<u16>().ok(),
            };
            set!(weight, w);
        }
        "font-style" => set!(italic, Some(lower == "italic" || lower == "oblique")),
        "font-family" => {
            let mono = ["mono", "consolas", "courier", "menlo", "monaco"].iter().any(|m| lower.contains(m));
            set!(mono, Some(mono));
        }
        "line-height" => {
            let lh = if lower == "normal" {
                Some(1.2)
            } else if let Ok(n) = lower.parse::<f32>() {
                Some(n)
            } else if let Some(p) = lower.strip_suffix('%') {
                p.parse::<f32>().ok().map(|p| p / 100.0)
            } else {
                css::length_px(v, style.font_size, 16.0, viewport).map(|px| px / style.font_size.max(1.0))
            };
            set!(line_height, lh);
        }
        "text-align" => {
            let a = match lower.as_str() {
                "left" | "start" => Some(TextAlign::Left),
                "center" | "-webkit-center" => Some(TextAlign::Center),
                "right" | "end" => Some(TextAlign::Right),
                "justify" => Some(TextAlign::Justify),
                _ => None,
            };
            set!(text_align, a);
        }
        "text-transform" => {
            let t = match lower.as_str() {
                "uppercase" => Some(Transform::Upper),
                "lowercase" => Some(Transform::Lower),
                "capitalize" => Some(Transform::Capitalize),
                "none" => Some(Transform::None),
                _ => None,
            };
            set!(transform, t);
        }
        "white-space" | "white-space-collapse" | "text-wrap" | "text-wrap-mode" => {
            style.nowrap = lower == "nowrap";
            style.pre = matches!(lower.as_str(), "pre" | "pre-wrap" | "pre-line" | "break-spaces" | "preserve");
        }
        "text-decoration-line" => {
            if lower.contains("none") {
                style.underline = false;
                style.strike = false;
            }
            if lower.contains("underline") {
                style.underline = true;
            }
            if lower.contains("line-through") {
                style.strike = true;
            }
        }
        "list-style-type" => set!(list_style, Some(lower.clone())),
        "visibility" => set!(visible, Some(lower != "hidden" && lower != "collapse")),
        "border-radius" | "border-radius-corner" => {
            let r = if lower.ends_with('%') { lower.trim_end_matches('%').parse::<f32>().ok().map(|p| if p >= 50.0 { 9999.0 } else { p }) } else { px_of(v, style, viewport) };
            if let Some(r) = r {
                style.radius = if name == "border-radius-corner" { style.radius.max(r) } else { r };
            }
        }
        "width" => set!(width, parse_len(v, style, viewport)),
        "height" => set!(height, parse_len(v, style, viewport)),
        "min-width" => set!(min_width, parse_len(v, style, viewport)),
        "min-height" => set!(min_height, parse_len(v, style, viewport)),
        "max-width" => set!(max_width, parse_len(v, style, viewport)),
        "max-height" => set!(max_height, parse_len(v, style, viewport)),
        "flex-direction" => {
            style.column = lower.starts_with("column");
            style.reverse = lower.ends_with("reverse");
        }
        "flex-wrap" => style.wrap = lower.starts_with("wrap"),
        "justify-content" => {
            let j = match lower.trim_start_matches("safe ").trim_start_matches("unsafe ") {
                "center" => Some(Justify::Center),
                "flex-end" | "end" | "right" => Some(Justify::End),
                "space-between" => Some(Justify::Between),
                "space-around" => Some(Justify::Around),
                "space-evenly" => Some(Justify::Evenly),
                "flex-start" | "start" | "left" | "normal" => Some(Justify::Start),
                _ => None,
            };
            set!(justify, j);
        }
        "align-items" => set!(align_items, align(&lower)),
        "align-self" => {
            if lower == "auto" {
                style.align_self = None;
            } else {
                style.align_self = align(&lower);
            }
        }
        "row-gap" => {
            if let Some(g) = px_of(v, style, viewport) {
                style.gap[0] = g;
            }
        }
        "column-gap" => {
            if let Some(g) = px_of(v, style, viewport) {
                style.gap[1] = g;
            }
        }
        "flex-grow" => set!(grow, lower.parse::<f32>().ok()),
        "flex-shrink" => set!(shrink, lower.parse::<f32>().ok()),
        "flex-basis" => {
            let b = if lower == "content" { Some(Len::Auto) } else { parse_len(v, style, viewport) };
            set!(basis, b);
        }
        "opacity" => {
            let o = if let Some(p) = lower.strip_suffix('%') { p.parse::<f32>().ok().map(|p| p / 100.0) } else { lower.parse::<f32>().ok() };
            set!(opacity, o.map(|o| o.clamp(0.0, 1.0)));
        }
        "overflow-x" | "overflow-y" => style.overflow_hidden = matches!(lower.as_str(), "hidden" | "auto" | "scroll" | "clip"),
        "grid-template-columns" => {
            let n = if let Some(inner) = lower.strip_prefix("repeat(") {
                inner.split(',').next().and_then(|c| c.trim().parse::<usize>().ok())
            } else {
                let t = css::tokens(&lower);
                (!t.is_empty() && lower != "none").then_some(t.len())
            };
            style.grid_columns = n;
        }
        "box-shadow" => style.shadow = lower != "none" && !lower.contains("inset"),
        _ => {}
    }
}

fn align(v: &str) -> Option<Align> {
    Some(match v {
        "stretch" | "normal" => Align::Stretch,
        "flex-start" | "start" | "self-start" => Align::Start,
        "center" => Align::Center,
        "flex-end" | "end" | "self-end" => Align::End,
        "baseline" | "first baseline" => Align::Baseline,
        _ => return None,
    })
}

/// A `linear-gradient(…)`'s angle and its first and last colors.
fn gradient(v: &str, current: Rgba) -> Option<(f32, Rgba, Rgba)> {
    let start = v.find("linear-gradient(")? + "linear-gradient(".len();
    let mut depth = 1;
    let mut end = v.len();
    for (i, c) in v[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = start + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let args = css::split_top(&v[start..end], b',');
    let mut angle = 180.0;
    let mut colors = Vec::new();
    for (i, a) in args.iter().enumerate() {
        let a = a.trim();
        if i == 0 {
            if let Some(deg) = a.strip_suffix("deg").and_then(|d| d.trim().parse::<f32>().ok()) {
                angle = deg;
                continue;
            }
            if let Some(dir) = a.strip_prefix("to ") {
                angle = match dir.trim() {
                    "top" => 0.0,
                    "right" => 90.0,
                    "left" => 270.0,
                    _ => 180.0,
                };
                continue;
            }
        }
        if let Some(c) = css::tokens(a).first().and_then(|t| css::parse_color(t, current)) {
            colors.push(c);
        }
    }
    Some((angle, *colors.first()?, *colors.last()?))
}
