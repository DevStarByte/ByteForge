//! Razor preview tabs: Ctrl+Shift+V on a `.razor` file shows the page drawn by ByteForge, "Open Preview
//! to the Side" (and the eye button on the tab strip) next to its source. The preview follows the editors
//! as you type (the page, the components it uses, their scoped CSS) and reads the app's stylesheets
//! (Bootstrap, app.css) from wwwroot. A click on an element finds it in the source; a double click goes
//! there.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use bf_core::razor::css::{Media, Sheet};
use bf_core::razor::dom::{self, Components, Doc, Kind, Options, Unit};
use gpui::{FocusHandle, Focusable, KeyDownEvent, ScrollHandle};

use super::*;
use crate::razor_preview::{self, HoverHandler, PickHandler};

pub(super) fn is_razor(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("razor"))
}

/// The text of a file: its open editor's (unsaved edits included), else None (read from disk).
pub(super) type EditorText = Rc<dyn Fn(&Path, &App) -> Option<String>>;
/// Shows a place in a file: (file, byte offset, go there and focus it).
pub(super) type OpenSource = Rc<dyn Fn(PathBuf, usize, bool, &mut Window, &mut App)>;

/// The page widths to choose from (None: the preview's own width).
const WIDTHS: [(Option<f32>, &str); 4] = [(None, "Fit"), (Some(1280.), "1280"), (Some(768.), "768"), (Some(390.), "390")];

/// What a component lookup reads: the project's components by name, with their texts cached.
struct Project {
    components: HashMap<String, PathBuf>,
    stylesheets: Vec<PathBuf>,
    web_roots: Vec<PathBuf>,
    indexed: Instant,
}

impl Project {
    fn index(file: &Path) -> Project {
        let dir = project_dir(file);
        let mut components = HashMap::new();
        // The project's own components win over a neighbor's of the same name.
        let solution = dir.parent().filter(|p| std::fs::read_dir(p).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "sln" || x == "slnx")))));
        if let Some(solution) = solution {
            collect_razor(solution, 0, &mut components);
        }
        let mut own = HashMap::new();
        collect_razor(&dir, 0, &mut own);
        components.extend(own);
        let web_roots = razor_preview::web_roots(&dir);
        let stylesheets = stylesheets(&dir, &web_roots);
        Project { components, stylesheets, web_roots, indexed: Instant::now() }
    }
}

pub(crate) fn project_dir(file: &Path) -> PathBuf {
    let start = file.parent().unwrap_or(Path::new("/"));
    let mut dir = Some(start);
    while let Some(d) = dir {
        if std::fs::read_dir(d).is_ok_and(|mut it| it.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "csproj")))) {
            return d.to_path_buf();
        }
        dir = d.parent();
    }
    start.to_path_buf()
}

pub(crate) fn collect_razor(dir: &Path, depth: usize, out: &mut HashMap<String, PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "bin" | "obj" | "node_modules" | "wwwroot" | ".git" | ".vs" | ".byteforge") && !name.starts_with('.') {
                collect_razor(&path, depth + 1, out);
            }
        } else if let Some(stem) = name.strip_suffix(".razor") {
            out.entry(stem.to_owned()).or_insert(path);
        }
    }
}

/// The app's stylesheets, in the order its host page links them (`index.html`, `App.razor`,
/// `_Host.cshtml`), else the usual places of Bootstrap and app.css.
fn stylesheets(project: &Path, web_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut hosts: Vec<(PathBuf, PathBuf)> = Vec::new();
    for root in web_roots {
        let proj = root.parent().unwrap_or(project).to_path_buf();
        for host in ["wwwroot/index.html", "Components/App.razor", "App.razor", "Pages/_Host.cshtml", "Pages/_Layout.cshtml", "Pages/Shared/_Layout.cshtml"] {
            let p = proj.join(host);
            if p.is_file() {
                hosts.push((p, root.clone()));
            }
        }
    }
    let mut out = Vec::new();
    for (host, root) in &hosts {
        let Ok(text) = std::fs::read_to_string(host) else { continue };
        for link in text.split("<link").skip(1) {
            let tag = link.split('>').next().unwrap_or("");
            if !tag.contains("stylesheet") {
                continue;
            }
            let Some(href) = tag.split("href=").nth(1) else { continue };
            let quote = href.chars().next().unwrap_or('"');
            let href = href.trim_start_matches(quote);
            let mut value = &href[..href.find(quote).unwrap_or(href.len())];
            // `@Assets["lib/bootstrap/dist/css/bootstrap.min.css"]`
            if let Some(inner) = value.strip_prefix("@Assets[") {
                value = inner.trim_matches(|c| c == '"' || c == '\'' || c == ']' || c == '\\');
            }
            if value.contains("://") || value.ends_with(".styles.css") || value.contains('@') {
                continue;
            }
            let p = root.join(value.trim_start_matches("~/").trim_start_matches('/'));
            if p.is_file() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    if out.is_empty() {
        for root in web_roots {
            for guess in ["lib/bootstrap/dist/css/bootstrap.min.css", "css/bootstrap/bootstrap.min.css", "bootstrap/bootstrap.min.css", "app.css", "css/app.css", "css/site.css"] {
                let p = root.join(guess);
                if p.is_file() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Component lookup for building a document: texts from open editors, else disk (cached by mtime).
struct Finder<'a> {
    project: &'a Project,
    editor_text: &'a EditorText,
    cache: &'a RefCell<HashMap<PathBuf, (u64, Rc<Unit>)>>,
    cx: &'a App,
}

/// A stamp of a file's current content: its text's hash when open, its modification time otherwise.
fn stamp(path: &Path, editor_text: &EditorText, cx: &App) -> (u64, Option<String>) {
    if let Some(text) = editor_text(path, cx) {
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        return (h.finish(), Some(text));
    }
    let mut h = DefaultHasher::new();
    std::fs::metadata(path).and_then(|m| m.modified()).ok().hash(&mut h);
    1u64.hash(&mut h);
    (h.finish(), None)
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&bytes)).replace("\r\n", "\n"))
}

impl Components for Finder<'_> {
    fn find(&self, name: &str) -> Option<Rc<Unit>> {
        let path = self.project.components.get(name)?;
        let (text_stamp, text) = stamp(path, self.editor_text, self.cx);
        let css_path = PathBuf::from(format!("{}.css", path.display()));
        let (css_stamp, css_text) = stamp(&css_path, self.editor_text, self.cx);
        let key = text_stamp ^ css_stamp.rotate_left(1);
        if let Some((k, unit)) = self.cache.borrow().get(path)
            && *k == key
        {
            return Some(unit.clone());
        }
        let text = text.or_else(|| read_text(path))?;
        let scoped_css = css_text.or_else(|| read_text(&css_path));
        let unit = Rc::new(Unit { path: path.clone(), page: bf_core::razor::parse(&text), scoped_css });
        self.cache.borrow_mut().insert(path.clone(), (key, unit.clone()));
        Some(unit)
    }
}

/// The preview of one `.razor` file.
pub(super) struct RazorView {
    path: PathBuf,
    focus: FocusHandle,
    scroll: ScrollHandle,
    width: Option<f32>,
    layout: bool,
    blocks: bool,
    hovered: Option<usize>,
    selected: Option<usize>,
    doc: Option<Rc<Doc>>,
    fingerprint: u64,
    project: Option<Project>,
    units: RefCell<HashMap<PathBuf, (u64, Rc<Unit>)>>,
    sheets: HashMap<PathBuf, (Option<SystemTime>, u32, Rc<Sheet>)>,
    /// The preview's width when it fits the page to itself.
    fit_width: f32,
    editor_text: EditorText,
    open_source: OpenSource,
}

impl Focusable for RazorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RazorView {
    pub(super) fn new(path: PathBuf, editor_text: EditorText, open_source: OpenSource, cx: &mut Context<Self>) -> Self {
        RazorView {
            path,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            width: None,
            layout: true,
            blocks: true,
            hovered: None,
            selected: None,
            doc: None,
            fingerprint: 0,
            project: None,
            units: RefCell::default(),
            sheets: HashMap::new(),
            fit_width: 1024.,
            editor_text,
            open_source,
        }
    }

    fn page_width(&self) -> f32 {
        self.width.unwrap_or(self.fit_width)
    }

    /// Builds the document again when anything it depends on changed.
    fn refresh(&mut self, cx: &App) {
        if self.project.as_ref().is_none_or(|p| p.indexed.elapsed().as_secs() >= 3) {
            self.project = Some(Project::index(&self.path));
        }
        let Some(project) = &self.project else { return };
        let width = self.page_width();
        let media = Media { width, dark: false };
        let mut h = DefaultHasher::new();
        (width as u32, self.layout).hash(&mut h);
        let root_text = (self.editor_text)(&self.path, cx).or_else(|| read_text(&self.path));
        root_text.hash(&mut h);
        let css_path = PathBuf::from(format!("{}.css", self.path.display()));
        stamp(&css_path, &self.editor_text, cx).0.hash(&mut h);
        let mut sheets = Vec::new();
        for p in &project.stylesheets {
            let modified = std::fs::metadata(p).and_then(|m| m.modified()).ok();
            modified.hash(&mut h);
            let sheet = match self.sheets.get(p) {
                Some((m, w, s)) if *m == modified && *w == width as u32 => s.clone(),
                _ => {
                    let s = Rc::new(Sheet::parse(&read_text(p).unwrap_or_default(), media));
                    self.sheets.insert(p.clone(), (modified, width as u32, s.clone()));
                    s
                }
            };
            sheets.push(sheet);
        }
        // The components the last document used.
        if let Some(doc) = &self.doc {
            for f in doc.files.iter().skip(1) {
                stamp(f, &self.editor_text, cx).0.hash(&mut h);
                stamp(&PathBuf::from(format!("{}.css", f.display())), &self.editor_text, cx).0.hash(&mut h);
            }
        }
        project.components.len().hash(&mut h);
        let fingerprint = h.finish();
        if fingerprint == self.fingerprint && self.doc.is_some() {
            return;
        }
        self.fingerprint = fingerprint;
        let Some(text) = root_text else {
            self.doc = None;
            return;
        };
        let scoped_css = (self.editor_text)(&css_path, cx).or_else(|| read_text(&css_path));
        let root = Rc::new(Unit { path: self.path.clone(), page: bf_core::razor::parse(&text), scoped_css });
        let finder = Finder { project, editor_text: &self.editor_text, cache: &self.units, cx };
        let doc = dom::build(&root, &finder, &sheets, Options { width, layout: self.layout });
        let len = doc.nodes.len();
        if self.hovered.is_some_and(|h| h >= len) {
            self.hovered = None;
        }
        if self.selected.is_some_and(|s| s >= len) {
            self.selected = None;
        }
        self.doc = Some(Rc::new(doc));
    }

    /// The element `ix` described like a CSS selector: `div#main.card.shadow`.
    fn describe(doc: &Doc, ix: usize) -> String {
        let node = &doc.nodes[ix];
        match &node.kind {
            Kind::Element { tag, .. } => {
                let mut s = tag.clone();
                if let Some(id) = node.attr("id") {
                    s.push('#');
                    s.push_str(id);
                }
                for c in node.attr("class").unwrap_or("").split_whitespace() {
                    s.push('.');
                    s.push_str(c);
                }
                s
            }
            Kind::Block(label) => format!("@{label}"),
            Kind::Component(name) => format!("<{name}>"),
            Kind::Text(_) | Kind::Expr(_) => String::new(),
        }
    }

    fn pick(&mut self, ix: usize, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.selected = Some(ix);
        cx.notify();
        let Some(doc) = &self.doc else { return };
        let node = &doc.nodes[ix];
        let Some(file) = doc.files.get(node.file).cloned() else { return };
        // Elements the preview made up (the page's html and body) have no place in the source.
        if ix == 0 || ix == doc.body {
            return;
        }
        let open = self.open_source.clone();
        let at = node.at;
        let focus = clicks >= 2;
        window.defer(cx, move |window, cx| open(file, at, focus, window, cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.scroll.bounds().size.height * 0.9;
        let y = self.scroll.offset().y;
        let set = |s: &Self, y: gpui::Pixels| {
            let max = s.scroll.max_offset().height;
            let o = s.scroll.offset();
            s.scroll.set_offset(gpui::point(o.x, y.clamp(-max, px(0.))));
        };
        match event.keystroke.key.as_str() {
            "up" => set(self, y + px(40.)),
            "down" => set(self, y - px(40.)),
            "pageup" => set(self, y + page),
            "pagedown" | "space" => set(self, y - page),
            "home" => set(self, px(0.)),
            "end" => set(self, -self.scroll.max_offset().height),
            "escape" => self.selected = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn toolbar_button<F: Fn(&mut Self) + 'static>(&self, id: &str, label: &str, on: bool, cx: &mut Context<Self>, f: F) -> impl IntoElement + use<F> {
        let t = Theme::global(cx);
        let fg = if on { t.c("editor.foreground") } else { t.c("foreground.muted") };
        let bg = if on { Some(t.c("toolbar.hoverBackground")) } else { None };
        let hover = t.c("toolbar.hoverBackground");
        div()
            .id(SharedString::from(format!("razor-{id}")))
            .debug_selector({
                let id = id.to_owned();
                move || format!("razor-{id}")
            })
            .px(px(7.))
            .py(px(2.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(fg)
            .when_some(bg, |d, bg| d.bg(bg))
            .hover(move |s| s.bg(hover))
            .child(label.to_owned())
            .on_click(cx.listener(move |v, _, _, cx| {
                f(v);
                v.fingerprint = 0;
                cx.notify();
            }))
    }
}

impl Render for RazorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let measured = self.scroll.bounds().size.width;
        if self.width.is_none() && measured > px(100.) && (f32::from(measured) - self.fit_width).abs() > 8.0 {
            self.fit_width = f32::from(measured).floor();
        }
        self.refresh(cx);
        let t = Theme::global(cx);
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let muted = t.c("foreground.muted");
        let border = t.c("editorWidget.border");

        // Toolbar: the page's title and route, widths, layout and blocks.
        let mut bar = div().flex_none().h(px(32.)).px(px(8.)).flex().flex_row().items_center().gap(px(4.)).border_b_1().border_color(border).text_size(px(12.)).text_color(t.c("editor.foreground"));
        if let Some(doc) = &self.doc {
            let title = doc.title.clone().unwrap_or_else(|| name.clone());
            bar = bar.child(div().mr(px(6.)).font_weight(gpui::FontWeight::SEMIBOLD).whitespace_nowrap().child(title));
        }
        for (w, label) in WIDTHS {
            bar = bar.child(self.toolbar_button(&format!("width-{label}"), label, self.width == w, cx, move |v| v.width = w));
        }
        if self.doc.as_ref().is_some_and(|d| d.layout.is_some()) {
            let label = format!("Layout ({})", self.doc.as_ref().and_then(|d| d.layout.clone()).unwrap_or_default());
            bar = bar.child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(border)).child(self.toolbar_button("layout", &label, self.layout, cx, |v| v.layout = !v.layout));
        }
        bar = bar.child(self.toolbar_button("blocks", "@ Blocks", self.blocks, cx, |v| v.blocks = !v.blocks));
        let shown = self.hovered.or(self.selected);
        if let (Some(doc), Some(ix)) = (&self.doc, shown) {
            bar = bar.child(div().flex_1()).child(div().text_color(muted).font_family(t.editor_font.clone()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(Self::describe(doc, ix)));
        }

        let weak = cx.entity().downgrade();
        let on_hover: HoverHandler = Rc::new({
            let weak = weak.clone();
            move |ix, _, cx| {
                let _ = weak.update(cx, |v, cx| {
                    if v.hovered != ix {
                        v.hovered = ix;
                        cx.notify();
                    }
                });
            }
        });
        let on_pick: PickHandler = Rc::new(move |ix, clicks, window, cx| {
            let _ = weak.update(cx, |v, cx| v.pick(ix, clicks, window, cx));
        });
        let page: gpui::AnyElement = match &self.doc {
            None => div().p(px(24.)).text_size(px(13.)).text_color(muted).child(format!("{name} can't be read. It may have been moved or deleted.")).into_any_element(),
            Some(doc) => {
                let ctx = razor_preview::Ctx {
                    doc,
                    web_roots: self.project.as_ref().map(|p| p.web_roots.clone()).unwrap_or_default(),
                    sans: t.ui_font.clone(),
                    mono: t.editor_font.clone(),
                    show_blocks: self.blocks,
                    hovered: self.hovered,
                    selected: self.selected,
                    accent: gpui::rgb(0x2f81f7).into(),
                    on_hover: on_hover.clone(),
                    on_pick,
                };
                razor_preview::render(&ctx)
            }
        };
        let page = match self.width {
            // Centered while it fits; from the left edge (scrolling sideways) when it doesn't.
            Some(w) => div()
                .flex()
                .when(f32::from(measured) >= w + 32., |d| d.justify_center())
                .p(px(16.))
                .bg(t.c("panel.background"))
                .min_h_full()
                .child(div().flex_none().w(px(w)).min_h(px(400.)).border_1().border_color(border).shadow_md().child(page))
                .into_any_element(),
            None => page,
        };
        let _ = window;
        div()
            .id("razor-preview")
            .debug_selector(|| "razor-preview".into())
            .key_context("RazorPreview")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(t.c("editor.background"))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(bar)
            .child(
                div()
                    .id("razor-page")
                    .debug_selector(|| "razor-page".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(self.width.is_some(), |d| d.overflow_x_scroll())
                    .track_scroll(&self.scroll)
                    .on_mouse_move(move |_, w, cx| on_hover(None, w, cx))
                    .child(page),
            )
    }
}

impl Workbench {
    /// Opens the preview of the active `.razor` file, here or (`side`) in the other editor group. On a
    /// preview, goes back to its source.
    pub(super) fn open_razor_preview(&mut self, side: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        if let Some(Page::Razor(source)) = self.tabs[ix].page.clone() {
            self.open_file(source, None, window, cx);
            return;
        }
        let Some(path) = self.tabs[ix].path.clone().filter(|p| is_razor(p)) else {
            self.log("Razor Preview: the current file isn't a Razor component (.razor).");
            return;
        };
        let source_group = self.tabs[ix].group;
        let group = if side { 1 - source_group } else { source_group };
        if let Some(existing) = self.tabs.iter().position(|t| matches!(&t.page, Some(Page::Razor(p)) if bf_core::paths::same_path(p, &path))) {
            if self.tabs[existing].group != group {
                self.tabs[existing].group = group;
                self.visible[group] = Some(existing);
                self.normalize_groups();
            }
            self.activate(existing, window, cx);
            if side {
                self.activate(ix, window, cx);
            }
            cx.notify();
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let editor = cx.new(|cx| {
            let mut e = EditorView::new("", None, cx);
            e.read_only = true;
            e
        });
        self.focus_group = group;
        self.add_tab(editor, None, format!("Preview {name}"), false, window, cx);
        if let Some(tab) = self.tabs.last_mut() {
            tab.page = Some(Page::Razor(path));
        }
        self.normalize_groups();
        if side {
            self.activate(ix, window, cx);
        }
        cx.notify();
    }

    /// The preview of `path`: its view, made on first use.
    pub(super) fn render_razor_page(&mut self, path: &Path, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if let Some(view) = self.razor_views.get(path) {
            // The page follows its editors: draw it again with the workbench.
            view.update(cx, |_, cx| cx.notify());
            return view.clone();
        }
        let weak = cx.entity().downgrade();
        let editor_text: EditorText = Rc::new({
            let weak = weak.clone();
            move |path: &Path, cx: &App| {
                let wb = weak.upgrade()?;
                let wb = wb.read(cx);
                let tab = wb.tabs.iter().find(|t| t.is_document() && t.path.as_deref().is_some_and(|p| bf_core::paths::same_path(p, path)))?;
                Some(tab.editor.read(cx).state.buffer.text())
            }
        });
        let open_source: OpenSource = Rc::new(move |file: PathBuf, at: usize, focus: bool, window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |wb, cx| wb.show_razor_source(file, at, focus, window, cx));
        });
        let view = cx.new(|cx| RazorView::new(path.to_path_buf(), editor_text, open_source, cx));
        self.razor_views.insert(path.to_path_buf(), view.clone());
        view
    }

    /// Moves the caret of `file`'s editor to byte `at`: in a visible editor without leaving the preview,
    /// or (`focus`, or the file isn't showing) opening the file there.
    fn show_razor_source(&mut self, file: PathBuf, at: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let showing = (0..2).filter_map(|g| self.visible[g]).find(|&i| self.tabs.get(i).is_some_and(|t| t.is_document() && t.path.as_deref().is_some_and(|p| bf_core::paths::same_path(p, &file))));
        if let Some(i) = showing {
            let editor = self.tabs[i].editor.clone();
            editor.update(cx, |e, cx| {
                let p = e.state.buffer.byte_to_point(at);
                e.go_to(p, cx);
            });
            if focus {
                self.activate(i, window, cx);
            }
            return;
        }
        if !focus {
            return;
        }
        let open = self.tabs.iter().find(|t| t.is_document() && t.path.as_deref().is_some_and(|p| bf_core::paths::same_path(p, &file))).map(|t| t.editor.clone());
        let point = match open {
            Some(editor) => editor.read(cx).state.buffer.byte_to_point(at),
            None => {
                let text = read_text(&file).unwrap_or_default();
                let before = &text[..at.min(text.len())];
                let line = before.matches('\n').count();
                let col = before.rsplit('\n').next().unwrap_or("").chars().count();
                Point { line, col }
            }
        };
        // Into the other group when the preview fills this one.
        if let Some(active) = self.active
            && matches!(self.tabs[active].page, Some(Page::Razor(_)))
            && self.tabs.iter().any(|t| t.group != self.tabs[active].group)
        {
            self.focus_group = 1 - self.tabs[active].group;
        }
        self.open_file(file, Some(point), window, cx);
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use crate::workbench::settings_page::view_tests::workbench;
    use gpui::{Modifiers, MouseButton};

    fn doc(view: &Entity<RazorView>, cx: &mut gpui::VisualTestContext) -> Rc<Doc> {
        view.read_with(cx, |v, _| v.doc.clone()).expect("the page is built")
    }

    fn source(wb: &Entity<Workbench>, file: &Path, cx: &mut gpui::VisualTestContext) -> Entity<EditorView> {
        wb.update(cx, |wb, _| wb.tabs.iter().find(|t| t.is_document() && t.path.as_deref() == Some(file)).map(|t| t.editor.clone())).expect("the source is open")
    }

    /// The preview draws the page with its components, follows the editor as you type, finds a clicked
    /// element in the source, and its toolbar turns the Razor blocks off.
    #[gpui::test]
    fn the_razor_preview_draws_follows_and_finds_the_source(cx: &mut gpui::TestAppContext) {
        let (guard, wb, cx) = workbench(cx, "razor-preview");
        let dir = guard.dir.join("App");
        std::fs::create_dir_all(dir.join("Pages")).unwrap();
        std::fs::create_dir_all(dir.join("Shared")).unwrap();
        std::fs::write(dir.join("App.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk.Web\" />").unwrap();
        std::fs::write(dir.join("Shared/Badge.razor"), "<span class=\"badge\">@Text</span>\n@code { [Parameter] public string Text { get; set; } }\n").unwrap();
        std::fs::write(dir.join("Shared/Badge.razor.css"), ".badge { background-color: #198754; padding: 2px 6px }\n").unwrap();
        let page = dir.join("Pages/Counter.razor");
        let text = "@page \"/counter\"\n<PageTitle>Counter</PageTitle>\n\n<h1>Counter</h1>\n\n<p>Count: @count <Badge Text=\"new\" /></p>\n\n@if (count > 0)\n{\n    <em>positive</em>\n}\n\n@code { int count = 0; }\n";
        std::fs::write(&page, text).unwrap();
        wb.update_in(cx, |wb, window, cx| {
            wb.open_file(page.clone(), None, window, cx);
            wb.open_markdown_preview(true, window, cx);
        });
        cx.run_until_parked();
        let view = wb.update(cx, |wb, _| wb.razor_views.get(&page).cloned()).expect("the preview's view");
        let d = doc(&view, cx);
        assert_eq!(d.title.as_deref(), Some("Counter"));
        let p = d.find("p").unwrap();
        assert_eq!(d.text(p).split_whitespace().collect::<Vec<_>>().join(" "), "Count: 0 new");
        let badge = d.nodes.iter().position(|n| n.attr("class") == Some("badge")).unwrap();
        assert!(d.nodes[badge].style.background.is_some(), "the component's scoped CSS applies");
        assert!(cx.debug_bounds("razor-page").is_some(), "the page is drawn");

        // Typing in the source shows up in the preview.
        let editor = source(&wb, &page, cx);
        editor.update(cx, |e, cx| e.replace_text_minimal(&text.replace("<h1>Counter</h1>", "<h1>Clicks</h1>"), cx));
        cx.run_until_parked();
        let d = doc(&view, cx);
        assert_eq!(d.text(d.find("h1").unwrap()), "Clicks");

        // A click on the heading puts the source's caret on it.
        let h1 = d.find("h1").unwrap();
        let bounds = cx.debug_bounds(Box::leak(format!("razor-el-{h1}").into_boxed_str())).expect("the heading is drawn");
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected), Some(h1));
        let caret = editor.read_with(cx, |e, _| e.state.caret());
        assert_eq!((caret.line, caret.col), (3, 0), "the caret is on <h1>");

        // The @if block is outlined and labeled; the toolbar's button turns that off.
        let block = d.nodes.iter().position(|n| matches!(&n.kind, Kind::Block(l) if l == "if (count > 0)")).expect("the @if block");
        assert!(cx.debug_bounds(Box::leak(format!("razor-el-{block}").into_boxed_str())).is_some());
        let toggle = cx.debug_bounds("razor-blocks").expect("the blocks button").center();
        cx.simulate_click(toggle, Modifiers::none());
        cx.run_until_parked();
        assert!(!view.read_with(cx, |v, _| v.blocks), "the button turned blocks off");
        drop(guard);
    }
}
