//! The Godot scene designer: a `.tscn` drawn by ByteForge with its scene tree, the canvas and an inspector.
//! 2D scenes and UI are shown as Godot places them; 3D scenes from the top, the front or the side. Nodes are
//! added (from Godot's classes, or any class name), instanced from other scenes, duplicated, copied and
//! pasted, renamed, reparented by dragging them in the tree, moved by dragging them on the canvas (Controls
//! also resized), deleted, and edited in the inspector; files dragged from the explorer are instanced
//! (scenes), shown (pictures) or attached (scripts). Every change is written into the file through its own
//! editor, so typing in the text shows here at once (and the other way round), and saving, undo and the
//! tab's modified mark work as for any file.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bf_core::godot::{self as gd, Family, Kind, Mode, Rect, Scene, SceneLayout, Value, View3};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollWheelEvent, SharedString, Subscription, Window, div, prelude::*, px,
};

use crate::actions::{Copy, Cut, Paste, Redo, Undo, ViewCode};
use crate::editor::{EditorEvent, EditorView};
use crate::explorer::DraggedEntry;
use crate::text_input::{InputEvent, TextInput};
use crate::theme::Theme;

mod view3d;

pub enum GodotEvent {
    /// F7: the scene's text (at this 0-based line).
    ViewCode { line: Option<usize> },
    /// Open a file of the project (a script, an instanced scene).
    Open(PathBuf),
    /// The 3D view wants Godot to build this copy of the scene (the module's `godotBake`).
    Bake(PathBuf),
}

/// A node dragged in the scene tree.
#[derive(Clone)]
pub struct DraggedNode {
    path: String,
    label: String,
}

impl Render for DraggedNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::global(cx);
        div().px_2().py_1().rounded(px(4.)).bg(t.bg("menu.background")).border_1().border_color(t.c("menu.border")).text_color(t.c("menu.foreground")).text_size(t.m("ui.size", 13.0)).child(self.label.clone())
    }
}

enum DragKind {
    /// Moving a node; the scene and layout as they were when the drag started.
    Move { node: usize, scene: Rc<Scene>, base: Rc<SceneLayout> },
    Resize { node: usize, hx: i8, hy: i8, scene: Rc<Scene>, base: Rc<SceneLayout> },
    /// Panning the canvas from this offset.
    Pan { from: (f32, f32) },
    /// The 3D view: turning the camera from this angle, sliding it from this target, moving a node (along an
    /// axis of the gizmo, else over the ground).
    Orbit { yaw: f32, pitch: f32 },
    Pan3 { target: [f32; 3] },
    Move3 { node: usize, axis: Option<usize>, origin: [f32; 3], scene: Rc<Scene>, base: Rc<SceneLayout> },
}

struct Drag {
    kind: DragKind,
    /// In window pixels.
    start: (f32, f32),
    moved: bool,
}

/// What the text input is editing.
#[derive(Clone, PartialEq, Debug)]
enum Editing {
    Prop(String),
    Rename(usize),
    NewProp,
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    AddNode,
    Instance,
}

/// Pictures' sizes, by file.
type ImageSizes = Rc<RefCell<HashMap<PathBuf, Option<(f32, f32)>>>>;
/// Properties to set (`Some`) or remove (`None`).
type Changes = Vec<(String, Option<String>)>;
/// Inspector rows: the property, its kind, and its default.
type Rows = Vec<(String, Kind, String)>;

const DRAG_THRESHOLD: f32 = 3.0;
const HANDLE: f32 = 7.0;

pub struct GodotDesigner {
    /// The `.tscn` file's editor: the designer reads and writes its text.
    editor: Entity<EditorView>,
    pub path: PathBuf,
    project: Option<PathBuf>,
    /// The scene as last read (kept while the text has an error, so typing doesn't blank it).
    scene: Option<Rc<Scene>>,
    error: Option<String>,
    last_text: String,
    /// The selected node, by its path (stays on it while other nodes change).
    selection: Option<String>,
    mode: Mode,
    zoom: f32,
    /// Where the canvas origin is in the canvas element, in pixels.
    offset: (f32, f32),
    fit_pending: bool,
    snap: bool,
    layout: Rc<SceneLayout>,
    /// The scene drawn while a drag goes on.
    preview: Option<Rc<Scene>>,
    drag: Option<Drag>,
    /// The canvas element's bounds in the window.
    canvas: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Project files read for instances and tile sets, by res:// path.
    files: Rc<RefCell<HashMap<String, Option<String>>>>,
    images: ImageSizes,
    /// The Add Node / Instance list, when open.
    picker: Option<Picker>,
    filter: Entity<TextInput>,
    input: Entity<TextInput>,
    editing: Option<Editing>,
    dropdown: Option<String>,
    refocus: bool,
    message: Option<(String, bool)>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
    /// The 3D view's camera, last picture, and Godot's bake of the scene (with the text it was asked for).
    cam: gd::Camera,
    view3: Rc<RefCell<view3d::Cache>>,
    baked: Option<Rc<Vec<gd::Baked>>>,
    bake_text: String,
    bake_task: Option<gpui::Task<()>>,
    bake_status: Option<(String, bool)>,
    /// What the layout was made from (the scene's address, the mode): it's made again only when they change.
    layout_key: Option<(usize, Mode)>,
}

impl EventEmitter<GodotEvent> for GodotDesigner {}

impl Focusable for GodotDesigner {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn rgba(c: u32) -> Hsla {
    gpui::rgba(c).into()
}

fn color(t: &Theme, key: &str, fallback: &str) -> Hsla {
    if t.has(key) { t.c(key) } else { t.c(fallback) }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl GodotDesigner {
    pub fn new(editor: Entity<EditorView>, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("", cx));
        let filter = cx.new(|cx| TextInput::new("Search, or type a class name", cx));
        let subs = vec![
            cx.subscribe(&editor, |this: &mut Self, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::Edited) {
                    this.reload(cx);
                }
            }),
            cx.subscribe(&filter, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Confirmed => this.pick_first(cx),
                InputEvent::Cancelled => {
                    this.picker = None;
                    this.refocus = true;
                    cx.notify();
                }
                _ => cx.notify(),
            }),
            cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Confirmed => this.finish_edit(true, cx),
                InputEvent::Cancelled => this.finish_edit(false, cx),
                _ => {}
            }),
        ];
        let project = gd::project_dir(&path);
        let mut this = Self {
            editor,
            path,
            project,
            scene: None,
            error: None,
            last_text: String::new(),
            selection: None,
            mode: Mode::TwoD,
            zoom: 1.0,
            offset: (40.0, 40.0),
            fit_pending: true,
            snap: false,
            layout: Rc::new(SceneLayout::default()),
            preview: None,
            drag: None,
            canvas: Rc::new(Cell::new(None)),
            files: Rc::new(RefCell::new(HashMap::new())),
            images: Rc::new(RefCell::new(HashMap::new())),
            picker: None,
            filter,
            input,
            editing: None,
            dropdown: None,
            refocus: false,
            message: None,
            focus: cx.focus_handle(),
            _subs: subs,
            cam: gd::Camera::default(),
            view3: Rc::new(RefCell::new(view3d::Cache::default())),
            baked: None,
            bake_text: String::new(),
            bake_task: None,
            bake_status: None,
            layout_key: None,
        };
        this.reload(cx);
        // A 3D scene opens in the top view.
        if let Some(s) = this.scene.clone()
            && gd::family(&this.class_of(&s, 0)) == Family::Node3D
        {
            this.mode = Mode::Perspective;
            this.load_old_bake();
        }
        this
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    #[cfg(test)]
    pub fn model(&self) -> Option<&Scene> {
        self.scene.as_deref()
    }

    #[cfg(test)]
    pub fn selected_path(&self) -> Option<&str> {
        self.selection.as_deref()
    }

    /// Where a canvas point is in the window.
    #[cfg(test)]
    pub fn window_point(&self, x: f32, y: f32) -> Option<Point<Pixels>> {
        let b = self.canvas.get()?;
        Some(b.origin + gpui::point(px(x * self.zoom + self.offset.0), px(y * self.zoom + self.offset.1)))
    }

    /// Where a world point shows in the 3D view, in the window.
    #[cfg(test)]
    pub fn window_point3(&self, p: [f32; 3]) -> Option<Point<Pixels>> {
        let b = self.canvas.get()?;
        let (x, y, _) = self.cam.project(p, f32::from(b.size.width), f32::from(b.size.height))?;
        Some(b.origin + gpui::point(px(x), px(y)))
    }

    #[cfg(test)]
    pub fn bake_status(&self) -> Option<&str> {
        self.bake_status.as_ref().map(|(m, _)| m.as_str())
    }

    #[cfg(test)]
    pub fn set_baked(&mut self, parts: Vec<gd::Baked>, cx: &mut Context<Self>) {
        self.baked = Some(Rc::new(parts));
        cx.notify();
    }

    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    #[cfg(test)]
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(m, _)| m.as_str())
    }

    /// Reads the file's text again when it isn't what the designer wrote (typed in the text, undone, reloaded).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).state.buffer.text();
        if text == self.last_text && (self.scene.is_some() || self.error.is_some()) {
            return;
        }
        self.last_text = text;
        // Other scenes may have changed too.
        self.files.borrow_mut().clear();
        match Scene::parse(&self.last_text) {
            Ok(scene) => {
                if self.selection.as_ref().is_some_and(|p| !scene.nodes.iter().any(|n| n.path == *p)) {
                    self.selection = None;
                }
                self.scene = Some(Rc::new(scene));
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.preview = None;
        self.drag = None;
        cx.notify();
    }

    /// Writes new text into the file (one undo step) and selects the node at `select` (an index in it).
    fn commit(&mut self, text: String, select: Option<usize>, cx: &mut Context<Self>) {
        match Scene::parse(&text) {
            Ok(scene) => {
                if let Some(path) = select.and_then(|i| scene.nodes.get(i)).map(|n| n.path.clone()) {
                    self.selection = Some(path);
                } else if self.selection.as_ref().is_some_and(|p| !scene.nodes.iter().any(|n| n.path == *p)) {
                    self.selection = None;
                }
                self.scene = Some(Rc::new(scene));
                self.error = None;
            }
            Err(e) => {
                self.message = Some((format!("That change would break the scene: {e}"), true));
                cx.notify();
                return;
            }
        }
        self.preview = None;
        if text != self.last_text {
            self.last_text = text.clone();
            self.editor.update(cx, |e, cx| e.replace_text_minimal(&text, cx));
        }
        cx.notify();
    }

    /// Changes the scene: `f` gets it and returns the new text and the node to select.
    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&Scene) -> Result<(String, Option<usize>), String>) {
        if self.error.is_some() {
            self.message = Some(("Fix the scene's text first (F7: View Code); the designer reads it again as you type.".into(), true));
            cx.notify();
            return;
        }
        let Some(scene) = self.scene.clone() else { return };
        match f(&scene) {
            Ok((text, select)) => {
                self.message = None;
                self.commit(text, select, cx);
            }
            Err(e) => {
                self.message = Some((e, true));
                cx.notify();
            }
        }
    }

    fn selected(&self) -> Option<usize> {
        let scene = self.scene.as_ref()?;
        let p = self.selection.as_ref()?;
        scene.nodes.iter().position(|n| n.path == *p)
    }

    /// The selected node, else the root (where new nodes go).
    fn target(&self) -> usize {
        self.selected().unwrap_or(0)
    }

    fn select(&mut self, node: Option<usize>, cx: &mut Context<Self>) {
        self.finish_edit(true, cx);
        self.dropdown = None;
        self.selection = node.and_then(|i| self.scene.as_ref()?.nodes.get(i)).map(|n| n.path.clone());
        cx.notify();
    }

    /// Selects the node written at a line of the text (the code's caret moved there).
    pub fn select_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(node) = self.scene.as_ref().and_then(|s| s.at_line(line)) else { return };
        if self.selected() != Some(node) && self.drag.is_none() && self.editing.is_none() {
            self.select(Some(node), cx);
        }
    }

    /// A project file's text by its res:// path (read once).
    fn read(&self, res: &str) -> Option<String> {
        let mut files = self.files.borrow_mut();
        files.entry(res.to_owned()).or_insert_with(|| self.project.as_deref().and_then(|p| gd::res_to_path(p, res)).and_then(|f| std::fs::read_to_string(f).ok())).clone()
    }

    /// A node's class: its type, or the type of the root of the scene it instances.
    fn class_of(&self, scene: &Scene, node: usize) -> String {
        let mut scene = scene.clone();
        let mut node = node;
        for _ in 0..4 {
            if let Some(t) = &scene.nodes[node].ty {
                return t.clone();
            }
            let Some(inner) = scene.instance_path(node).and_then(|p| self.read(&p)).and_then(|t| Scene::parse(&t).ok()) else { break };
            scene = inner;
            node = 0;
        }
        "Node".into()
    }

    fn res_path(&self, file: &Path) -> Option<String> {
        gd::path_to_res(self.project.as_deref()?, file)
    }

    // ───────────── actions ─────────────

    pub fn delete_selection(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected() else { return };
        let parent = self.scene.as_ref().and_then(|s| s.nodes[node].parent);
        self.change(cx, |s| Ok((s.remove(&[node])?, parent)));
    }

    fn duplicate_selection(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected() else { return };
        self.change(cx, |s| s.duplicate(node).map(|(t, i)| (t, Some(i))));
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(node) = self.selected().filter(|&n| n != 0) else { return false };
        let Some(text) = self.scene.as_ref().map(|s| s.copy_text(node)) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.delete_selection(cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        let parent = self.target();
        self.change(cx, |s| s.paste(parent, &text).map(|(t, i)| (t, Some(i))));
    }

    fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(node) = self.selected() else { return };
        self.change(cx, |s| s.move_among_siblings(node, down).map(|(t, i)| (t, Some(i))));
    }

    /// Adds a node of `class` under the selected node (as Godot's editor would set it up).
    fn add_node(&mut self, class: &str, cx: &mut Context<Self>) {
        let class = class.trim();
        if class.is_empty() || !class.chars().all(|c| c.is_alphanumeric() || c == '_') {
            self.message = Some((format!("\"{class}\" isn't a class name."), true));
            cx.notify();
            return;
        }
        let Some(scene) = self.scene.clone() else { return };
        let parent = self.target();
        let parent_class = self.class_of(&scene, parent);
        let mut props: Vec<(&str, String)> = Vec::new();
        if gd::family(class) == Family::Control {
            if gd::is_container(&parent_class) {
                props.push(("layout_mode", "2".into()));
            } else if let Some(info) = gd::class(class) {
                props.extend(info.new_props.iter().map(|(k, v)| (*k, (*v).to_owned())));
            }
        }
        let name = class.to_owned();
        self.picker = None;
        self.change(cx, |s| Ok(s.add_node(parent, class, &name, &props)).map(|(t, i)| (t, Some(i))));
    }

    fn instance(&mut self, res: &str, at: Option<(f32, f32)>, cx: &mut Context<Self>) {
        let Some(scene) = self.scene.clone() else { return };
        if self.res_path(&self.path).as_deref() == Some(res) {
            self.message = Some(("A scene can't instance itself.".into(), true));
            cx.notify();
            return;
        }
        let parent = self.target();
        let props = at.and_then(|(x, y)| self.place_props(&scene, parent, res_root_family(self, res), x, y)).unwrap_or_default();
        self.picker = None;
        self.change(cx, |s| {
            let refs: Vec<(&str, String)> = props.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            Ok(s.instance(parent, res, &refs)).map(|(t, i)| (t, Some(i)))
        });
    }

    /// Where a node dropped at a canvas point goes in its parent (a position), when the views agree.
    fn place_props(&self, scene: &Scene, parent: usize, family: Family, x: f32, y: f32) -> Option<Vec<(String, String)>> {
        if self.mode == Mode::Perspective {
            return (family == Family::Node3D).then(|| self.ground3(x, y)).flatten().and_then(|w| gd::local_point3(&self.layout, scene, parent, w));
        }
        let fits = matches!((self.mode, family), (Mode::TwoD, Family::Node2D) | (Mode::ThreeD(_), Family::Node3D));
        if !fits {
            return None;
        }
        gd::local_point(&self.layout, scene, parent, self.mode, x, y)
    }

    /// The node at a canvas point.
    fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.mode == Mode::Perspective { self.pick3(x, y) } else { self.layout.hit(x, y, 6.0 / self.zoom) }
    }

    /// A file dropped from the explorer at a canvas point (`None`: on a tree row, `onto` that node).
    fn drop_file(&mut self, file: &Path, at: Option<(f32, f32)>, onto: Option<usize>, cx: &mut Context<Self>) {
        let Some(res) = self.res_path(file) else {
            self.message = Some((format!("{} isn't in this Godot project.", file_name(file)), true));
            cx.notify();
            return;
        };
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let target = onto.or_else(|| at.and_then(|(x, y)| self.hit_at(x, y)));
        match ext.as_str() {
            "tscn" | "scn" => {
                if let Some(n) = onto {
                    self.selection = self.scene.as_ref().map(|s| s.nodes[n].path.clone());
                }
                self.instance(&res, at, cx);
            }
            "gd" | "cs" => {
                let Some(node) = target.or_else(|| self.selected()) else { return };
                self.change(cx, |s| Ok((s.set_resource(node, "script", "Script", &res), Some(node))));
            }
            "png" | "jpg" | "jpeg" | "webp" | "svg" | "bmp" | "tga" => {
                let Some(scene) = self.scene.clone() else { return };
                if let Some(n) = onto {
                    self.selection = Some(scene.nodes[n].path.clone());
                }
                let parent = self.target();
                let (class, family) = match self.mode {
                    Mode::TwoD if gd::family(&self.class_of(&scene, parent)) == Family::Control => ("TextureRect", Family::Control),
                    Mode::TwoD => ("Sprite2D", Family::Node2D),
                    Mode::ThreeD(_) | Mode::Perspective => ("Sprite3D", Family::Node3D),
                };
                let pos = at.and_then(|(x, y)| self.place_props(&scene, parent, family, x, y)).unwrap_or_default();
                let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| class.to_owned());
                let name: String = stem.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
                self.change(cx, |s| {
                    let refs: Vec<(&str, String)> = pos.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                    let (text, ix) = s.add_node(parent, class, if name.is_empty() { class } else { &name }, &refs);
                    let added = Scene::parse(&text)?;
                    Ok((added.set_resource(ix, "texture", "Texture2D", &res), Some(ix)))
                });
            }
            _ => {
                self.message = Some((format!("{} can't go into a scene (drop a scene, a picture or a script).", file_name(file)), true));
                cx.notify();
            }
        }
    }

    fn toggle_visible(&mut self, node: usize, cx: &mut Context<Self>) {
        let Some(scene) = self.scene.clone() else { return };
        let hidden = scene.value(node, "visible") == Some(Value::Bool(false));
        self.change(cx, |s| Ok((s.set_props(node, &[("visible", if hidden { None } else { Some("false".into()) })]), Some(node))));
    }

    fn view_code(&mut self, cx: &mut Context<Self>) {
        let line = self.selected().and_then(|n| Some(self.scene.as_ref()?.line_of(n)));
        cx.emit(GodotEvent::ViewCode { line });
    }

    fn open_res(&mut self, res: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.project.as_deref().and_then(|p| gd::res_to_path(p, res)) {
            cx.emit(GodotEvent::Open(f));
        }
    }

    /// Arrow keys: the node moves by a canvas unit (8 with Ctrl).
    fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if self.mode == Mode::Perspective {
            return self.nudge3(dx, dy, cx);
        }
        let Some(node) = self.selected() else { return };
        let (layout, mode) = (self.layout.clone(), self.mode);
        self.change(cx, |s| {
            let changes = gd::move_changes(s, &layout, node, mode, dx, dy, None)?;
            let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            Ok((s.set_props(node, &refs), Some(node)))
        });
    }

    /// Zooms and scrolls so the scene (or the selection, with `selection`) fills the canvas.
    fn frame(&mut self, selection: bool) {
        if self.mode == Mode::Perspective {
            return self.frame3(selection);
        }
        let Some(b) = self.canvas.get() else {
            self.fit_pending = true;
            return;
        };
        let mut r = selection.then(|| self.selected().and_then(|n| self.layout.bounds_of(n))).flatten().or(self.layout.extent);
        if self.mode == Mode::TwoD && !selection {
            let (vw, vh) = gd::viewport_size(self.project.as_deref());
            let vp = Rect::new(0.0, 0.0, vw, vh);
            r = Some(r.map_or(vp, |e| e.union(&vp)));
        }
        let Some(r) = r else {
            self.zoom = 1.0;
            self.offset = (f32::from(b.size.width) / 2.0, f32::from(b.size.height) / 2.0);
            return;
        };
        let (w, h) = (f32::from(b.size.width) - 80.0, f32::from(b.size.height) - 80.0);
        self.zoom = (w / r.w.max(1.0)).min(h / r.h.max(1.0)).clamp(0.02, 8.0);
        self.offset = (f32::from(b.size.width) / 2.0 - (r.x + r.w / 2.0) * self.zoom, f32::from(b.size.height) / 2.0 - (r.y + r.h / 2.0) * self.zoom);
        self.fit_pending = false;
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.fit_pending = true;
        }
        cx.notify();
    }

    // ───────────── the canvas's mouse ─────────────

    /// A window point on the canvas: in canvas units, or (the 3D view) pixels from its corner.
    fn to_canvas(&self, p: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.canvas.get()?;
        if self.mode == Mode::Perspective {
            return Some((f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y)));
        }
        Some(((f32::from(p.x - b.origin.x) - self.offset.0) / self.zoom, (f32::from(p.y - b.origin.y) - self.offset.1) / self.zoom))
    }

    /// The selection's resize handles (a Control that a container doesn't place): (hx, hy, square), canvas units.
    fn handles(&self) -> Vec<(i8, i8, Rect)> {
        let Some(node) = self.selected() else { return Vec::new() };
        if !matches!(self.layout.frames.get(&node), Some(gd::Frame::Control { in_container: false, .. })) || self.mode != Mode::TwoD {
            return Vec::new();
        }
        let Some(r) = self.layout.bounds_of(node) else { return Vec::new() };
        let s = HANDLE / self.zoom;
        let mut out = Vec::new();
        for hy in [-1i8, 0, 1] {
            for hx in [-1i8, 0, 1] {
                if hx == 0 && hy == 0 {
                    continue;
                }
                let x = r.x + (hx as f32 + 1.0) * r.w / 2.0;
                let y = r.y + (hy as f32 + 1.0) * r.h / 2.0;
                out.push((hx, hy, Rect::new(x - s / 2.0, y - s / 2.0, s, s)));
            }
        }
        out
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.finish_edit(true, cx);
        self.dropdown = None;
        self.picker = None;
        let start = (f32::from(event.position.x), f32::from(event.position.y));
        if self.mode == Mode::Perspective {
            return self.mouse_down3(event, start, cx);
        }
        if event.button != MouseButton::Left {
            self.drag = Some(Drag { kind: DragKind::Pan { from: self.offset }, start, moved: false });
            return;
        }
        let (Some(scene), Some(p)) = (self.scene.clone(), self.to_canvas(event.position)) else { return };
        if let Some((hx, hy, _)) = self.handles().into_iter().find(|(_, _, r)| r.contains(p.0, p.1))
            && let Some(node) = self.selected()
        {
            self.drag = Some(Drag { kind: DragKind::Resize { node, hx, hy, scene, base: self.layout.clone() }, start, moved: false });
            return;
        }
        match self.layout.hit(p.0, p.1, 6.0 / self.zoom) {
            Some(node) => {
                self.select(Some(node), cx);
                if event.click_count >= 2 {
                    // An instance opens its scene; a node with a script, the script.
                    if let Some(res) = scene.instance_path(node).or_else(|| scene.script_path(node)) {
                        self.open_res(&res, cx);
                    }
                    return;
                }
                self.drag = Some(Drag { kind: DragKind::Move { node, scene, base: self.layout.clone() }, start, moved: false });
            }
            None => {
                self.select(None, cx);
                self.drag = Some(Drag { kind: DragKind::Pan { from: self.offset }, start, moved: false });
            }
        }
        cx.notify();
    }

    /// The property changes of a move or resize drag, (dx, dy) in canvas units from where it started.
    fn drag_changes(&self, kind: &DragKind, dx: f32, dy: f32) -> Option<(usize, Result<Changes, String>)> {
        let step = match self.mode {
            Mode::TwoD => 8.0,
            Mode::ThreeD(_) | Mode::Perspective => gd::UNITS_PER_METER / 4.0,
        };
        match kind {
            DragKind::Move { node, scene, base } => Some((*node, gd::move_changes(scene, base, *node, self.mode, dx, dy, self.snap.then_some(step)))),
            DragKind::Resize { node, hx, hy, scene, base } => Some((*node, Ok(gd::resize_changes(scene, base, *node, *hx, *hy, dx, dy)))),
            _ => None,
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else { return };
        if event.pressed_button.is_none() {
            return;
        }
        let now = (f32::from(event.position.x), f32::from(event.position.y));
        let (dx, dy) = (now.0 - drag.start.0, now.1 - drag.start.1);
        if !drag.moved && (dx.abs() > DRAG_THRESHOLD || dy.abs() > DRAG_THRESHOLD) {
            drag.moved = true;
        }
        if !drag.moved {
            return;
        }
        if self.mode == Mode::Perspective {
            return self.mouse_move3(now, cx);
        }
        if let DragKind::Pan { from } = drag.kind {
            self.offset = (from.0 + dx, from.1 + dy);
            cx.notify();
            return;
        }
        let kind = std::mem::replace(&mut drag.kind, DragKind::Pan { from: (0.0, 0.0) });
        if let Some((node, Ok(changes))) = self.drag_changes(&kind, dx / self.zoom, dy / self.zoom)
            && let DragKind::Move { scene, .. } | DragKind::Resize { scene, .. } = &kind
        {
            let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            self.preview = Scene::parse(&scene.set_props(node, &refs)).ok().map(Rc::new);
        }
        if let Some(d) = &mut self.drag {
            d.kind = kind;
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if self.mode == Mode::Perspective {
            return self.mouse_up3(drag, (f32::from(event.position.x), f32::from(event.position.y)), cx);
        }
        self.preview = None;
        if !drag.moved {
            cx.notify();
            return;
        }
        let (dx, dy) = ((f32::from(event.position.x) - drag.start.0) / self.zoom, (f32::from(event.position.y) - drag.start.1) / self.zoom);
        match self.drag_changes(&drag.kind, dx, dy) {
            Some((node, Ok(changes))) if !changes.is_empty() => {
                self.change(cx, |s| {
                    let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                    Ok((s.set_props(node, &refs), Some(node)))
                });
            }
            Some((_, Err(e))) => self.message = Some((e, true)),
            _ => {}
        }
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let d = event.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        if self.mode == Mode::Perspective {
            self.zoom3(dy, cx);
            cx.stop_propagation();
            return;
        }
        if event.modifiers.secondary() || event.modifiers.control {
            // Zoom around the mouse.
            let Some(b) = self.canvas.get() else { return };
            let (mx, my) = (f32::from(event.position.x - b.origin.x), f32::from(event.position.y - b.origin.y));
            let factor = (1.0 + dy / 400.0).clamp(0.5, 2.0);
            let zoom = (self.zoom * factor).clamp(0.02, 16.0);
            self.offset = (mx - (mx - self.offset.0) * zoom / self.zoom, my - (my - self.offset.1) * zoom / self.zoom);
            self.zoom = zoom;
        } else {
            self.offset = (self.offset.0 + dx, self.offset.1 + dy);
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        if self.mode == Mode::Perspective {
            return self.zoom3(if factor > 1.0 { 100.0 } else { -100.0 }, cx);
        }
        let Some(b) = self.canvas.get() else { return };
        let (mx, my) = (f32::from(b.size.width) / 2.0, f32::from(b.size.height) / 2.0);
        let zoom = (self.zoom * factor).clamp(0.02, 16.0);
        self.offset = (mx - (mx - self.offset.0) * zoom / self.zoom, my - (my - self.offset.1) * zoom / self.zoom);
        self.zoom = zoom;
        cx.notify();
    }

    fn on_drop_file(&mut self, entry: &DraggedEntry, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.to_canvas(window.mouse_position());
        self.drop_file(entry.path(), at, None, cx);
        window.focus(&self.focus);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.focus_handle(cx).is_focused(window) || self.filter.focus_handle(cx).is_focused(window) || self.scene.is_none() {
            return;
        }
        let key = &event.keystroke;
        let m = key.modifiers;
        let secondary = m.secondary() && !m.alt;
        let step = if secondary { 8.0 } else { 1.0 };
        let arrow = match key.key.as_str() {
            "left" => Some((-step, 0.0)),
            "right" => Some((step, 0.0)),
            "up" => Some((0.0, -step)),
            "down" => Some((0.0, step)),
            _ => None,
        };
        if let Some((dx, dy)) = arrow {
            self.nudge(dx, dy, cx);
            cx.stop_propagation();
            return;
        }
        let handled = match key.key.as_str() {
            "delete" | "backspace" if !m.modified() => {
                self.delete_selection(cx);
                true
            }
            "escape" => {
                if self.picker.take().is_none() {
                    self.select(None, cx);
                }
                cx.notify();
                true
            }
            "f2" => {
                if let Some(n) = self.selected() {
                    self.start_edit(Editing::Rename(n), window, cx);
                }
                true
            }
            "f" if !m.modified() => {
                self.frame(self.selected().is_some());
                cx.notify();
                true
            }
            "a" if secondary && m.shift => {
                self.open_picker(Picker::AddNode, window, cx);
                true
            }
            "d" if secondary => {
                self.duplicate_selection(cx);
                true
            }
            "z" if secondary => {
                self.editor.update(cx, |e, cx| e.undo_redo(m.shift, cx));
                true
            }
            "y" if secondary => {
                self.editor.update(cx, |e, cx| e.undo_redo(true, cx));
                true
            }
            "c" if secondary && !m.shift => {
                self.copy_selection(cx);
                true
            }
            "x" if secondary && !m.shift => {
                self.cut_selection(cx);
                true
            }
            "v" if secondary && !m.shift => {
                self.paste(cx);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    // ───────────── the inspector's editing ─────────────

    fn start_edit(&mut self, what: Editing, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.scene.clone() else { return };
        let Some(node) = self.selected().or(match what {
            Editing::Rename(n) => Some(n),
            _ => None,
        }) else {
            return;
        };
        let text = match &what {
            Editing::Prop(key) => match scene.prop(node, key) {
                Some(raw) => match (prop_kind(&self.class_of(&scene, node), key), Value::parse(raw)) {
                    (Kind::Text, Some(Value::Str(s))) => s,
                    _ => raw.to_owned(),
                },
                None => String::new(),
            },
            Editing::Rename(n) => scene.nodes[*n].name.clone(),
            Editing::NewProp => String::new(),
        };
        self.input = cx.new(|cx| {
            let mut i = TextInput::new(if what == Editing::NewProp { "key = value" } else { "" }, cx);
            i.set_text(text, cx);
            i.select_all_text(cx);
            i
        });
        self._subs.truncate(2);
        self._subs.push(cx.subscribe(&self.input, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::Confirmed => this.finish_edit(true, cx),
            InputEvent::Cancelled => this.finish_edit(false, cx),
            _ => {}
        }));
        self.dropdown = None;
        self.editing = Some(what);
        window.focus(&self.input.focus_handle(cx));
        cx.notify();
    }

    fn finish_edit(&mut self, apply: bool, cx: &mut Context<Self>) {
        let Some(what) = self.editing.take() else { return };
        self.refocus = true;
        cx.notify();
        if !apply {
            return;
        }
        let text = self.input.read(cx).text().to_owned();
        match what {
            Editing::Rename(n) => self.change(cx, |s| s.rename(n, &text).map(|t| (t, Some(n)))),
            Editing::Prop(key) => self.set_value(&key, &text, cx),
            Editing::NewProp => {
                let Some((k, v)) = text.split_once('=') else {
                    if !text.trim().is_empty() {
                        self.message = Some(("Write it as key = value (a Godot value: 1.5, \"text\", Vector2(1, 2)...).".into(), true));
                    }
                    return;
                };
                let (k, v) = (k.trim().to_owned(), v.trim().to_owned());
                if k.is_empty() || k.contains(char::is_whitespace) {
                    self.message = Some((format!("\"{k}\" isn't a property name."), true));
                    return;
                }
                self.set_value(&k, &v, cx);
            }
        }
    }

    /// Sets a property from the inspector (empty: back to its default, i.e. removed from the file).
    fn set_value(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let Some(node) = self.selected() else { return };
        let Some(scene) = self.scene.clone() else { return };
        let kind = prop_kind(&self.class_of(&scene, node), key);
        let value = match to_godot(kind, text) {
            Ok(v) => v,
            Err(e) => {
                self.message = Some((e, true));
                cx.notify();
                return;
            }
        };
        if scene.prop(node, key).map(str::to_owned) == value {
            return;
        }
        let key = key.to_owned();
        self.change(cx, |s| Ok((s.set_props(node, &[(key.as_str(), value)]), Some(node))));
    }

    fn click_value(&mut self, key: String, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref() == Some(&Editing::Prop(key.clone())) {
            return;
        }
        self.finish_edit(true, cx);
        match kind {
            Kind::Bool => {
                let Some(node) = self.selected() else { return };
                let Some(scene) = self.scene.clone() else { return };
                let default = gd::prop_info(&self.class_of(&scene, node), &key).map(|p| p.default == "true").unwrap_or(false);
                let now = match scene.value(node, &key) {
                    Some(Value::Bool(b)) => b,
                    _ => default,
                };
                // Back to the default removes it, as Godot saves it.
                let value = if now != default { None } else { Some((!now).to_string()) };
                self.change(cx, |s| Ok((s.set_props(node, &[(key.as_str(), value)]), Some(node))));
            }
            Kind::Enum(_) => {
                self.dropdown = if self.dropdown.as_ref() == Some(&key) { None } else { Some(key) };
                cx.notify();
            }
            _ => self.start_edit(Editing::Prop(key), window, cx),
        }
    }

    fn open_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(true, cx);
        self.picker = Some(picker);
        self.filter.update(cx, |f, cx| {
            f.set_text("", cx);
        });
        window.focus(&self.filter.focus_handle(cx));
        cx.notify();
    }

    fn filter_text(&self, cx: &App) -> String {
        self.filter.read(cx).text().trim().to_lowercase()
    }

    /// The project's scenes (for Instance), by res:// path.
    fn project_scenes(&self) -> Vec<String> {
        let Some(root) = self.project.clone() else { return Vec::new() };
        let mut out = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else { continue };
            for e in read.flatten() {
                let p = e.path();
                let name = file_name(&p);
                if p.is_dir() {
                    if !name.starts_with('.') && !p.join(".gdignore").exists() {
                        stack.push(p);
                    }
                } else if gd::is_scene(&p)
                    && let Some(res) = gd::path_to_res(&root, &p)
                {
                    out.push(res);
                }
            }
        }
        out.sort();
        out
    }

    /// Enter in the picker: the first match (or, adding a node, the typed class name).
    fn pick_first(&mut self, cx: &mut Context<Self>) {
        let f = self.filter_text(cx);
        match self.picker {
            Some(Picker::AddNode) => {
                let typed = self.filter.read(cx).text().trim().to_owned();
                let hit = gd::CLASSES.iter().filter(|c| !c.group.is_empty()).find(|c| c.name.to_lowercase() == f).or_else(|| gd::CLASSES.iter().filter(|c| !c.group.is_empty()).find(|c| c.name.to_lowercase().contains(&f)));
                let class = hit.map(|c| c.name.to_owned()).unwrap_or(typed);
                self.add_node(&class, cx);
            }
            Some(Picker::Instance) => {
                if let Some(res) = self.project_scenes().into_iter().find(|s| s.to_lowercase().contains(&f)) {
                    self.instance(&res, None, cx);
                }
            }
            None => {}
        }
        self.refocus = true;
    }
}

/// The class of an instanced scene's root, by its path.
fn res_root_family(this: &GodotDesigner, res: &str) -> Family {
    this.read(res).and_then(|t| Scene::parse(&t).ok()).map_or(Family::Node, |s| gd::family(&this.class_of(&s, 0)))
}

fn prop_kind(class: &str, key: &str) -> Kind {
    gd::prop_info(class, key).map_or(Kind::Other, |p| p.kind)
}

/// The inspector's text as a Godot value (`None`: removed). Shorthands: `1, 2` for vectors, `#rrggbb` for
/// colors, plain text for strings.
fn to_godot(kind: Kind, text: &str) -> Result<Option<String>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let nums = |n: usize| -> Option<Vec<f64>> {
        let v: Vec<f64> = t.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        (v.len() == n).then_some(v)
    };
    let out = match kind {
        Kind::Text => return Ok(Some(gd::quote(text))),
        Kind::Float => match Value::parse(t) {
            Some(Value::Num(n)) => gd::fmt_float(n),
            _ => return Err(format!("\"{t}\" isn't a number.")),
        },
        Kind::Int | Kind::Enum(_) => match Value::parse(t) {
            Some(Value::Num(n)) if n.fract() == 0.0 => gd::fmt_num(n),
            _ => return Err(format!("\"{t}\" isn't a whole number.")),
        },
        Kind::Vec2 if nums(2).is_some() => {
            let n = nums(2).unwrap_or_default();
            gd::fmt_vec2(n[0], n[1])
        }
        Kind::Vec3 if nums(3).is_some() => {
            let n = nums(3).unwrap_or_default();
            gd::fmt_vec3(n[0], n[1], n[2])
        }
        Kind::Color if t.starts_with('#') && (t.len() == 7 || t.len() == 9) => {
            let hex = u32::from_str_radix(&t[1..], 16).map_err(|_| format!("\"{t}\" isn't a color."))?;
            let v = if t.len() == 7 { (hex << 8) | 0xff } else { hex };
            let c = |s: u32| gd::fmt_num((((v >> s) & 0xff) as f64 / 255.0 * 1000.0).round() / 1000.0);
            format!("Color({}, {}, {}, {})", c(24), c(16), c(8), c(0))
        }
        _ => {
            if Value::parse(t).is_none() {
                return Err(format!("\"{t}\" isn't a Godot value (like 1.5, \"text\", Vector2(1, 2), ExtResource(\"1_x\"))."));
            }
            t.to_owned()
        }
    };
    Ok(Some(out))
}

// ───────────── drawing ─────────────

impl GodotDesigner {
    fn compute_layout(&mut self, window: &Window, cx: &App) {
        let Some(scene) = self.preview.clone().or_else(|| self.scene.clone()) else { return };
        let key = (Rc::as_ptr(&scene) as usize, self.mode);
        if self.layout_key == Some(key) {
            return;
        }
        self.layout_key = Some(key);
        let text_system = window.text_system().clone();
        let family = Theme::global(cx).ui_font.clone();
        let measure = move |s: &str, size: f32| -> f32 {
            if s.is_empty() {
                return 0.0;
            }
            let run = gpui::TextRun { len: s.len(), font: gpui::font(family.clone()), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            f32::from(text_system.shape_line(SharedString::from(s.to_owned()), px(size), &[run], None).width)
        };
        let read = |res: &str| self.read(res);
        let images = self.images.clone();
        let image = move |p: &Path| *images.borrow_mut().entry(p.to_path_buf()).or_insert_with(|| gd::image_size(p));
        let ctx = gd::Ctx { project: self.project.as_deref(), viewport: gd::viewport_size(self.project.as_deref()), measure: &measure, read: &read, image_size: &image };
        let lay = gd::layout(&scene, self.mode, &ctx);
        // While dragging, the frames stay those of the scene the drag started from.
        self.layout = Rc::new(lay);
    }

    fn render_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::global(cx);
        if self.scene.is_none() {
            let error = self.error.clone().unwrap_or_default();
            return div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .text_color(color(&t, "godotDesigner.foreground", "sideBar.foreground"))
                .child(div().child(format!("The designer can't read {}.", file_name(&self.path))))
                .child(div().text_color(t.c("foreground.muted")).child(error))
                .child(div().child("Fix the scene's text (F7: View Code); the designer reads it again as you type."))
                .into_any_element();
        }
        self.compute_layout(window, cx);
        if self.fit_pending {
            if self.canvas.get().is_some() {
                self.frame(false);
            } else {
                // The canvas gets its size when it's painted: frame the scene on the next frame.
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        }
        if self.mode == Mode::Perspective {
            return self.render_view3d(cx);
        }
        let z = self.zoom;
        let off = self.offset;
        let lay = self.layout.clone();
        let selected = self.selected();
        let sel_color = color(&t, "godotDesigner.selection", "focusBorder");
        let grid = t.c_or("godotDesigner.grid", 0x8080801a);
        let axis_x = t.c_or("godotDesigner.axisX", 0xd94a4a99);
        let axis_y = t.c_or("godotDesigner.axisY", match self.mode {
            Mode::ThreeD(View3::Top) => 0x4a7bd999,
            _ => 0x5bbf5099,
        });
        let frame_color = t.c_or("godotDesigner.viewport", 0x7a8ee0cc);
        let marker_color = t.c_or("godotDesigner.marker", 0xe0c050ff);
        let viewport = (self.mode == Mode::TwoD).then(|| gd::viewport_size(self.project.as_deref()));
        let canvas_cell = self.canvas.clone();
        let painted = lay.clone();
        let painter = gpui::canvas(
            move |bounds, _, _| {
                canvas_cell.set(Some(bounds));
                bounds
            },
            move |_, bounds, window, _| {
                let o = bounds.origin;
                let sp = |(x, y): (f32, f32)| gpui::point(o.x + px(x * z + off.0), o.y + px(y * z + off.1));
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                // The grid: lines at least 16 px apart.
                let mut step = 8.0f32;
                while step * z < 16.0 {
                    step *= 2.0;
                }
                while step * z > 64.0 && step > 1.0 {
                    step /= 2.0;
                }
                let (x0, x1) = ((-off.0) / z, (w - off.0) / z);
                let (y0, y1) = ((-off.1) / z, (h - off.1) / z);
                let mut gx = (x0 / step).floor() * step;
                while gx <= x1 {
                    window.paint_quad(gpui::fill(Bounds::new(sp((gx, y0)), gpui::size(px(1.), px(h))), if gx == 0.0 { axis_y } else { grid }));
                    gx += step;
                }
                let mut gy = (y0 / step).floor() * step;
                while gy <= y1 {
                    window.paint_quad(gpui::fill(Bounds::new(sp((x0, gy)), gpui::size(px(w), px(1.))), if gy == 0.0 { axis_x } else { grid }));
                    gy += step;
                }
                if let Some((vw, vh)) = viewport {
                    let mut b = gpui::PathBuilder::stroke(px(1.5));
                    b.add_polygon(&[sp((0.0, 0.0)), sp((vw, 0.0)), sp((vw, vh)), sp((0.0, vh))], true);
                    if let Ok(p) = b.build() {
                        window.paint_path(p, frame_color);
                    }
                }
                for d in &painted.items {
                    for s in &d.shapes {
                        for ring in &s.rings {
                            if ring.len() < 2 {
                                continue;
                            }
                            let pts: Vec<Point<Pixels>> = ring.iter().map(|p| sp(*p)).collect();
                            if s.closed
                                && let Some(f) = s.fill
                                && ring.len() >= 3
                            {
                                let mut b = gpui::PathBuilder::fill();
                                b.add_polygon(&pts, true);
                                if let Ok(p) = b.build() {
                                    window.paint_path(p, rgba(f));
                                }
                            }
                            if let Some(c) = s.stroke {
                                let mut b = gpui::PathBuilder::stroke(px(1.));
                                b.add_polygon(&pts, s.closed);
                                if let Ok(p) = b.build() {
                                    window.paint_path(p, rgba(c));
                                }
                            }
                        }
                    }
                    if let Some(m) = d.marker {
                        let c = sp(m);
                        let r = px(if Some(d.node) == selected { 6. } else { 4. });
                        let mut b = gpui::PathBuilder::fill();
                        b.add_polygon(&[gpui::point(c.x, c.y - r), gpui::point(c.x + r, c.y), gpui::point(c.x, c.y + r), gpui::point(c.x - r, c.y)], true);
                        if let Ok(p) = b.build() {
                            window.paint_path(p, if Some(d.node) == selected { sel_color } else { marker_color });
                        }
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        // Pictures and text over the shapes.
        let place = move |r: Rect| div().absolute().left(px(r.x * z + off.0)).top(px(r.y * z + off.1)).w(px((r.w * z).max(0.0))).h(px((r.h * z).max(0.0)));
        let mut overlays: Vec<AnyElement> = Vec::new();
        let names = self.scene.clone();
        let marker_count = lay.items.iter().filter(|d| d.marker.is_some() && !d.inner).count();
        for d in &lay.items {
            if let Some((file, r)) = &d.image
                && r.w * z >= 1.0
            {
                overlays.push(place(*r).child(gpui::img(file.clone()).size_full()).into_any_element());
            }
            if let Some(text) = &d.text
                && text.size * z >= 4.0
                && !text.text.is_empty()
            {
                let el = place(text.rect)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when(text.valign == 1, |e| e.justify_center())
                    .when(text.valign == 2, |e| e.justify_end())
                    .text_size(px(text.size * z))
                    .line_height(px((text.size * 1.4375).round() * z))
                    .text_color(rgba(text.color))
                    .children(text.text.lines().map(|l| {
                        div().whitespace_nowrap().when(text.align == 1, |e| e.text_center()).when(text.align == 2, |e| e.text_right()).child(l.to_owned())
                    }));
                overlays.push(el.into_any_element());
            }
            // Names next to markers (not too many, not for instanced scenes' insides).
            if let (Some((mx, my)), Some(scene)) = (d.marker, &names)
                && !d.inner
                && (marker_count <= 150 || Some(d.node) == selected)
            {
                let name = scene.nodes.get(d.node).map(|n| n.name.clone()).unwrap_or_default();
                overlays.push(
                    div()
                        .absolute()
                        .left(px(mx * z + off.0 + 7.))
                        .top(px(my * z + off.1 - 8.))
                        .text_size(px(11.))
                        .whitespace_nowrap()
                        .text_color(if Some(d.node) == selected { sel_color } else { t.c("foreground.muted") })
                        .child(name)
                        .into_any_element(),
                );
            }
        }
        let selection = selected.and_then(|n| lay.bounds_of(n)).map(|r| {
            div().absolute().left(px(r.x * z + off.0 - 2.)).top(px(r.y * z + off.1 - 2.)).w(px(r.w * z + 4.)).h(px(r.h * z + 4.)).border_1().border_dashed().border_color(sel_color)
        });
        let handle_bg = t.c_or("formDesigner.handleBackground", 0xffffffff);
        let handle_border = t.c_or("formDesigner.handleBorder", 0x000000ff);
        let handles: Vec<_> = self.handles().into_iter().map(|(_, _, r)| place(r).bg(handle_bg).border_1().border_color(handle_border)).collect();
        div()
            .id("godot-view")
            .debug_selector(|| "godot-view".into())
            .absolute()
            .inset_0()
            .overflow_hidden()
            .font_family(t.ui_font.clone())
            .child(painter)
            .children(overlays)
            .children(selection)
            .children(handles)
            .into_any_element()
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::global(cx);
        let fg = color(&t, "godotDesigner.foreground", "sideBar.foreground");
        let hover = t.c("list.hoverBackground");
        let active = t.c("list.activeSelectionBackground");
        let muted = t.c("foreground.muted");
        let drop_bg = t.c("list.dropBackground");
        let Some(scene) = self.scene.clone() else { return div().into_any_element() };
        let selected = self.selected();
        let mut rows = Vec::new();
        for (i, n) in scene.nodes.iter().enumerate() {
            let is_sel = selected == Some(i);
            let id = format!("godot-node-{i}");
            let hidden = scene.value(i, "visible") == Some(Value::Bool(false));
            let class = self.class_of(&scene, i);
            let can_hide = gd::family(&class) != Family::Node || class == "CanvasLayer";
            let script = scene.script_path(i);
            let instance = scene.instance_path(i);
            let label = if let (Some(Editing::Rename(r)), true) = (&self.editing, true)
                && *r == i
            {
                div().flex_1().min_w_0().child(self.input.clone()).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_1()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(div().text_color(if hidden { muted } else { fg }).child(n.name.clone()))
                    .child(div().text_color(muted).text_size(px(11.)).child(scene.type_label(i)))
                    .into_any_element()
            };
            let dragged = DraggedNode { path: n.path.clone(), label: n.name.clone() };
            rows.push(
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id.clone())
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(6. + 14. * n.depth as f32))
                    .pr_1()
                    .py(px(2.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(is_sel, |d| d.bg(active))
                    .hover(move |s| s.bg(hover))
                    .drag_over::<DraggedNode>(move |s, _, _, _| s.bg(drop_bg))
                    .drag_over::<DraggedEntry>(move |s, _, _, _| s.bg(drop_bg))
                    .child(label)
                    .when_some(instance.clone(), |d, res| {
                        d.child(div().id(SharedString::from(format!("godot-open-scene-{i}"))).px_1().text_color(muted).child("⧉").tooltip(crate::workbench::tooltip(format!("Open {res}"))).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_res(&res, cx);
                        })))
                    })
                    .when_some(script.clone(), |d, res| {
                        d.child(div().id(SharedString::from(format!("godot-open-script-{i}"))).px_1().text_color(muted).child("✎").tooltip(crate::workbench::tooltip(format!("Open {res}"))).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_res(&res, cx);
                        })))
                    })
                    .when(can_hide, |d| {
                        d.child(div().id(SharedString::from(format!("godot-visible-{i}"))).px_1().text_color(muted).child(if hidden { "◌" } else { "●" }).tooltip(crate::workbench::tooltip(if hidden { "Show" } else { "Hide" })).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_visible(i, cx);
                        })))
                    })
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        this.select(Some(i), cx);
                        if e.click_count() >= 2 {
                            this.start_edit(Editing::Rename(i), w, cx);
                        }
                    }))
                    .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
                    .on_drop(cx.listener(move |this, d: &DraggedNode, _, cx| {
                        let Some(scene) = this.scene.clone() else { return };
                        let Some(node) = scene.nodes.iter().position(|n| n.path == d.path) else { return };
                        if node == i {
                            return;
                        }
                        this.change(cx, |s| s.reparent(node, i, None).map(|(t, ix)| (t, Some(ix))));
                    }))
                    .on_drop(cx.listener(move |this, e: &DraggedEntry, _, cx| this.drop_file(e.path(), None, Some(i), cx))),
            );
        }
        div().children(rows).into_any_element()
    }

    fn render_left(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = Theme::global(cx);
        let fg = color(&t, "godotDesigner.foreground", "sideBar.foreground");
        let hover = t.c("toolbar.hoverBackground");
        let line = color(&t, "godotDesigner.border", "editorWidget.border");
        let has_sel = self.selected().is_some_and(|n| n != 0);
        let button = |id: &'static str, label: &'static str, tip: &'static str| {
            div().id(id).debug_selector(move || id.into()).px(px(5.)).py(px(1.)).rounded(px(4.)).cursor_pointer().text_color(fg).hover(move |s| s.bg(hover)).child(label).tooltip(crate::workbench::tooltip(tip))
        };
        div()
            .flex_none()
            .w(t.m("godotDesigner.treeWidth", 250.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg("sideBar.background"))
            .border_r_1()
            .border_color(line)
            .text_size(t.m("ui.size", 13.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .p_1()
                    .border_b_1()
                    .border_color(line)
                    .child(button("godot-add-node", "+ Node", "Add a child node (Ctrl+Shift+A)").on_click(cx.listener(|this, _, w, cx| this.open_picker(Picker::AddNode, w, cx))))
                    .child(button("godot-instance", "+ Scene", "Instance a scene as a child (or drag a .tscn here)").on_click(cx.listener(|this, _, w, cx| this.open_picker(Picker::Instance, w, cx))))
                    .when(has_sel, |d| {
                        d.child(button("godot-duplicate", "Duplicate", "Ctrl+D").on_click(cx.listener(|this, _, _, cx| this.duplicate_selection(cx))))
                            .child(button("godot-delete", "Delete", "Del").on_click(cx.listener(|this, _, _, cx| this.delete_selection(cx))))
                            .child(button("godot-up", "↑", "Move up among its siblings").on_click(cx.listener(|this, _, _, cx| this.move_selection(false, cx))))
                            .child(button("godot-down", "↓", "Move down among its siblings").on_click(cx.listener(|this, _, _, cx| this.move_selection(true, cx))))
                    }),
            )
            .child(div().id("godot-tree").flex_1().min_h_0().overflow_y_scroll().p_1().child(self.render_tree(cx)))
    }

    fn render_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.picker?;
        let t = Theme::global(cx);
        let fg = t.c("menu.foreground");
        let muted = t.c("foreground.muted");
        let hover = t.c("list.hoverBackground");
        let f = self.filter_text(cx);
        let mut list = div().flex().flex_col();
        match picker {
            Picker::AddNode => {
                let typed = self.filter.read(cx).text().trim().to_owned();
                let mut any = false;
                for (group, classes) in gd::addable() {
                    let hits: Vec<_> = classes.into_iter().filter(|c| f.is_empty() || c.name.to_lowercase().contains(&f)).collect();
                    if hits.is_empty() {
                        continue;
                    }
                    any = true;
                    list = list.child(div().px_2().pt_2().text_size(px(11.)).text_color(muted).child(group));
                    for c in hits {
                        let name = c.name;
                        let id = format!("godot-class-{name}");
                        list = list.child(div().id(SharedString::from(id.clone())).debug_selector(move || id.clone()).px_3().py(px(2.)).cursor_pointer().text_color(fg).hover(move |s| s.bg(hover)).child(name).on_click(cx.listener(move |this, _, _, cx| this.add_node(name, cx))));
                    }
                }
                if !typed.is_empty() && !gd::CLASSES.iter().any(|c| c.name.eq_ignore_ascii_case(&typed)) {
                    let label = format!("Add a {typed} (a class of the project or of Godot)");
                    list = list.child(div().id("godot-class-custom").px_3().py(px(4.)).cursor_pointer().text_color(fg).hover(move |s| s.bg(hover)).child(label).on_click(cx.listener(move |this, _, _, cx| this.add_node(&typed, cx))));
                } else if !any {
                    list = list.child(div().p_2().text_color(muted).child("No class matches."));
                }
            }
            Picker::Instance => {
                let scenes: Vec<String> = self.project_scenes().into_iter().filter(|s| f.is_empty() || s.to_lowercase().contains(&f)).collect();
                if self.project.is_none() {
                    list = list.child(div().p_2().text_color(muted).child("This scene isn't in a Godot project (no project.godot above it)."));
                } else if scenes.is_empty() {
                    list = list.child(div().p_2().text_color(muted).child("No scene matches."));
                }
                for res in scenes {
                    let id = format!("godot-scene-{res}");
                    let r = res.clone();
                    list = list.child(div().id(SharedString::from(id.clone())).debug_selector(move || id.clone()).px_3().py(px(2.)).cursor_pointer().text_color(fg).hover(move |s| s.bg(hover)).child(res).on_click(cx.listener(move |this, _, _, cx| this.instance(&r, None, cx))));
                }
            }
        }
        let title = match picker {
            Picker::AddNode => "Add a child node",
            Picker::Instance => "Instance a scene",
        };
        Some(
            div()
                .id("godot-picker")
                .absolute()
                .top(px(8.))
                .left(px(8.))
                .w(px(320.))
                .max_h(px(460.))
                .flex()
                .flex_col()
                .bg(t.bg("menu.background"))
                .border_1()
                .border_color(t.c("menu.border"))
                .rounded(px(6.))
                .shadow(t.shadow("widget.shadow"))
                .text_size(t.m("ui.size", 13.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().px_2().pt_2().text_color(muted).child(title))
                .child(div().p_2().child(self.filter.clone()))
                .child(div().id("godot-picker-list").flex_1().min_h_0().overflow_y_scroll().pb_2().child(list))
                .into_any_element(),
        )
    }

    fn render_inspector(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = Theme::global(cx);
        let fg = color(&t, "godotDesigner.foreground", "sideBar.foreground");
        let muted = t.c("foreground.muted");
        let hover = t.c("list.hoverBackground");
        let line = color(&t, "godotDesigner.border", "editorWidget.border");
        let row_h = t.m("formDesigner.rowHeight", 22.0);
        let label_w = px(150.);
        let mut body = div().flex().flex_col();
        let scene = self.scene.clone();
        let mut header = div();
        if let (Some(scene), Some(node)) = (&scene, self.selected()) {
            let class = self.class_of(scene, node);
            let n = &scene.nodes[node];
            header = div()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(line)
                .child(div().text_color(fg).child(n.name.clone()))
                .child(div().text_size(px(11.)).text_color(muted).child(match scene.instance_path(node) {
                    Some(p) => format!("{class} (instance of {p})"),
                    None => class.clone(),
                }))
                .when_some(scene.script_path(node), |d, res| {
                    let r = res.clone();
                    d.child(div().id("godot-script-link").text_size(px(11.)).text_color(t.c("textLink.foreground")).cursor_pointer().child(format!("Script: {res}")).on_click(cx.listener(move |this, _, _, cx| this.open_res(&r, cx))))
                });
            let section = scene.section(node);
            let mut shown: Vec<String> = Vec::new();
            let mut groups: Vec<(String, Rows)> = gd::properties(&class).into_iter().map(|(g, props)| (g.to_owned(), props.iter().map(|p| (p.name.to_owned(), p.kind, p.default.to_owned())).collect())).collect();
            for (_, rows) in &groups {
                shown.extend(rows.iter().map(|r| r.0.clone()));
            }
            // What the file sets that the catalog doesn't know (a script's exported properties, metadata...).
            let others: Rows = section.props.iter().filter(|p| !shown.contains(&p.key)).map(|p| (p.key.clone(), Kind::Other, String::new())).collect();
            if !others.is_empty() {
                groups.insert(0, ("Set in the scene".into(), others));
            }
            for (group, rows) in groups {
                body = body.child(div().px_2().pt_2().pb(px(2.)).text_size(px(11.)).text_color(muted).child(group));
                for (key, kind, default) in rows {
                    let raw = section.prop(&key).map(str::to_owned);
                    let set = raw.is_some();
                    let editing = self.editing.as_ref() == Some(&Editing::Prop(key.clone()));
                    let id = format!("godot-prop-{key}");
                    let shown_text = match (&raw, kind) {
                        (Some(r), Kind::Text) => Value::parse(r).and_then(|v| v.str().map(str::to_owned)).unwrap_or_else(|| r.clone()),
                        (Some(r), Kind::Enum(names)) => r.parse::<usize>().ok().and_then(|i| names.get(i)).filter(|n| !n.is_empty()).map_or(r.clone(), |n| format!("{n} ({r})")),
                        (Some(r), Kind::Resource) => Value::parse(r).and_then(|v| match v.resource()? {
                            (true, _) => scene.ext_path(&v),
                            (false, id) => scene.sub_resource(id).and_then(|s| s.attr("type")).map(|t| format!("{t} (in the scene)")),
                        }).unwrap_or_else(|| r.clone()),
                        (Some(r), _) => r.clone(),
                        (None, Kind::Enum(names)) => default.parse::<usize>().ok().and_then(|i| names.get(i)).map_or(default.clone(), |n| (*n).to_owned()),
                        (None, Kind::Text) => Value::parse(&default).and_then(|v| v.str().map(str::to_owned)).unwrap_or_default(),
                        (None, _) => default.clone(),
                    };
                    let swatch = (kind == Kind::Color).then(|| raw.as_deref().or(Some(default.as_str())).and_then(Value::parse).and_then(|v| gd::color_rgba(&v))).flatten();
                    let value_el: AnyElement = if editing {
                        div().flex_1().min_w_0().child(self.input.clone()).into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(if set { fg } else { muted })
                            .when(set, |d| d.font_weight(gpui::FontWeight::BOLD))
                            .when_some(swatch, |d, c| d.child(div().flex_none().size(px(12.)).border_1().border_color(line).bg(rgba(c))))
                            .child(shown_text.replace('\n', " ⏎ "))
                            .into_any_element()
                    };
                    let (k, k2) = (key.clone(), key.clone());
                    body = body.child(
                        div()
                            .id(SharedString::from(id.clone()))
                            .debug_selector(move || id.clone())
                            .min_h(row_h)
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(line)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(div().flex_none().w(label_w).px_2().text_color(fg).whitespace_nowrap().overflow_hidden().child(key.clone()))
                            .child(value_el)
                            .when(set && !editing, |d| {
                                d.child(div().id(SharedString::from(format!("godot-reset-{key}"))).px_1().text_color(muted).child("↺").tooltip(crate::workbench::tooltip("Back to the default (removes it from the file)")).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.set_value(&k2, "", cx);
                                    },
                                )))
                            })
                            .on_click(cx.listener(move |this, _, w, cx| this.click_value(k.clone(), kind, w, cx))),
                    );
                    if self.dropdown.as_ref() == Some(&key)
                        && let Kind::Enum(names) = kind
                    {
                        let mut list = div().py_1().bg(t.bg("menu.background")).border_b_1().border_color(line);
                        for (i, name) in names.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                            let key = key.clone();
                            let id = format!("godot-option-{key}-{i}");
                            list = list.child(div().id(SharedString::from(id.clone())).debug_selector(move || id.clone()).pl(px(158.)).py(px(2.)).cursor_pointer().text_color(fg).hover(move |s| s.bg(hover)).child(*name).on_click(cx.listener(move |this, _, _, cx| {
                                this.dropdown = None;
                                this.set_value(&key, &i.to_string(), cx);
                            })));
                        }
                        body = body.child(list);
                    }
                }
            }
            let adding = self.editing == Some(Editing::NewProp);
            body = body.child(
                div()
                    .id("godot-add-prop")
                    .min_h(row_h)
                    .flex()
                    .items_center()
                    .px_2()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |s| s.bg(hover))
                    .when(adding, |d| d.child(div().flex_1().child(self.input.clone())))
                    .when(!adding, |d| d.child("+ Set another property (key = value)"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        if this.editing != Some(Editing::NewProp) {
                            this.finish_edit(true, cx);
                            this.start_edit(Editing::NewProp, w, cx);
                        }
                    })),
            );
        } else if scene.is_some() {
            body = body.child(div().p_2().text_color(muted).child("Select a node to see its properties."));
        }
        let message = self.message.clone().map(|(m, error)| div().p_2().border_t_1().border_color(line).text_color(if error { t.c_or("errorForeground", 0xf14c4cff) } else { muted }).child(m));
        div()
            .flex_none()
            .w(t.m("godotDesigner.inspectorWidth", 320.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg("sideBar.background"))
            .border_l_1()
            .border_color(line)
            .text_size(t.m("ui.size", 13.0))
            .child(header)
            .child(div().id("godot-inspector").flex_1().min_h_0().overflow_y_scroll().child(body))
            .children(message)
    }
}

impl Render for GodotDesigner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) && self.editing.is_none() && (self.input.focus_handle(cx).is_focused(window) || self.filter.focus_handle(cx).is_focused(window)) {
            window.focus(&self.focus);
        }
        let t = Theme::global(cx);
        let fg = t.c("breadcrumb.foreground");
        let muted = t.c("foreground.muted");
        let hover = t.c("toolbar.hoverBackground");
        let active = t.c("list.activeSelectionBackground");
        let has_scene = self.scene.is_some();
        let mode = self.mode;
        if mode == Mode::Perspective {
            self.maybe_bake(cx);
        }
        let persp = mode == Mode::Perspective;
        let bake_status = persp.then(|| self.bake_status.clone()).flatten();
        let button = |id: &'static str, label: SharedString| div().id(id).debug_selector(move || id.into()).px(px(6.)).py(px(1.)).rounded(px(4.)).cursor_pointer().hover(move |s| s.bg(hover)).child(label);
        let choice = |id: &'static str, label: &'static str, on: bool| button(id, label.into()).when(on, |d| d.bg(active));
        let toolbar = div()
            .flex_none()
            .h(t.m("breadcrumb.height", 22.0) + px(4.))
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .bg(t.bg("breadcrumb.background"))
            .border_b_1()
            .border_color(t.c("breadcrumb.border"))
            .text_size(t.m("breadcrumb.fontSize", 12.0))
            .text_color(fg)
            .child(div().whitespace_nowrap().mr_2().child(format!("{} [Scene]", file_name(&self.path))))
            .child(choice("godot-mode-2d", "2D", mode == Mode::TwoD).on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::TwoD, cx))))
            .child(choice("godot-mode-3d", "3D", persp).tooltip(crate::workbench::tooltip("The scene in 3D, with a camera")).on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Perspective, cx))))
            .child(choice("godot-mode-top", "Top", mode == Mode::ThreeD(View3::Top)).on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::ThreeD(View3::Top), cx))))
            .child(choice("godot-mode-front", "Front", mode == Mode::ThreeD(View3::Front)).on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::ThreeD(View3::Front), cx))))
            .child(choice("godot-mode-side", "Side", mode == Mode::ThreeD(View3::Side)).on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::ThreeD(View3::Side), cx))))
            .child(div().flex_1())
            .child(div().text_color(muted).whitespace_nowrap().child(if persp {
                "Drag: orbit · right-drag or Shift: pan · wheel: zoom · F: frame"
            } else {
                "Wheel: scroll · Ctrl+wheel: zoom · drag empty space: pan · F: frame"
            }))
            .children(bake_status.map(|(text, error)| {
                let short = if error { "Godot: couldn't build".to_owned() } else { text.clone() };
                div()
                    .id("godot-bake-status")
                    .ml_2()
                    .whitespace_nowrap()
                    .text_color(if error { t.c_or("errorForeground", 0xf14c4cff) } else { muted })
                    .child(short)
                    .tooltip(crate::workbench::tooltip(text))
            }))
            .child(choice("godot-snap", "Snap", self.snap).tooltip(crate::workbench::tooltip("Snap moves to 8 px (2D) or 25 cm (3D)")).on_click(cx.listener(|this, _, _, cx| {
                this.snap = !this.snap;
                cx.notify();
            })))
            .child(button("godot-zoom-out", "−".into()).on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / 1.25, cx))))
            .child(button("godot-zoom-reset", if persp { "Frame".into() } else { format!("{}%", (self.zoom * 100.0).round()).into() }).on_click(cx.listener(|this, _, _, cx| {
                this.frame(false);
                cx.notify();
            })))
            .child(button("godot-zoom-in", "+".into()).on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.25, cx))))
            .child(button("godot-view-code", "View Code".into()).on_click(cx.listener(|this, _, _, cx| this.view_code(cx))));
        let error_bar = self.error.clone().filter(|_| has_scene).map(|e| {
            div().flex_none().px_2().py_1().bg(t.c_or("inputValidation.errorBackground", 0x5a1d1dff)).text_color(t.c_or("errorForeground", 0xf14c4cff)).text_size(px(12.)).child(format!("The scene's text has an error; showing it as it last was. {e}"))
        });
        let view = self.render_canvas(window, cx);
        let picker = self.render_picker(cx);
        let surface = div()
            .id("godot-canvas")
            .debug_selector(|| "godot-canvas".into())
            .absolute()
            .inset_0()
            .bg(color(&t, "godotDesigner.background", "editor.background"))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .drag_over::<DraggedEntry>(|s, _, _, _| s.cursor(gpui::CursorStyle::DragCopy))
            .on_drop(cx.listener(Self::on_drop_file))
            .child(view);
        let canvas = div().relative().flex_1().min_w_0().h_full().child(surface).children(picker);
        div()
            .key_context("FormDesigner")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .font_family(t.ui_font.clone())
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &ViewCode, _, cx| this.view_code(cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.editor.update(cx, |e, cx| e.undo_redo(false, cx))))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.editor.update(cx, |e, cx| e.undo_redo(true, cx))))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.copy_selection(cx);
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| this.cut_selection(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .child(toolbar)
            .children(error_bar)
            .child(div().flex_1().min_h_0().flex().when(has_scene, |d| d.child(self.render_left(cx))).child(canvas).when(has_scene, |d| d.child(self.render_inspector(cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_shorthands() {
        assert_eq!(to_godot(Kind::Vec2, "10, -2.5"), Ok(Some("Vector2(10, -2.5)".into())));
        assert_eq!(to_godot(Kind::Vec3, "1,2,3"), Ok(Some("Vector3(1, 2, 3)".into())));
        assert_eq!(to_godot(Kind::Color, "#ff0000"), Ok(Some("Color(1, 0, 0, 1)".into())));
        assert_eq!(to_godot(Kind::Float, "2"), Ok(Some("2.0".into())));
        assert_eq!(to_godot(Kind::Text, "Say \"hi\""), Ok(Some("\"Say \\\"hi\\\"\"".into())));
        assert_eq!(to_godot(Kind::Int, " "), Ok(None));
        assert!(to_godot(Kind::Int, "1.5").is_err());
        assert!(to_godot(Kind::Other, "Vector2(1,").is_err());
        assert_eq!(to_godot(Kind::Other, "ExtResource(\"1_a\")"), Ok(Some("ExtResource(\"1_a\")".into())));
    }
}
