//! The designer's 3D view: the scene from an orbit camera, solid and shaded. ByteForge draws what the file
//! describes (primitive meshes, CSG and collision shapes) at once; the Godot module then has Godot load the
//! scene headless and hand back everything its scripts and models built (a bake), which takes its place. Baked
//! meshes are kept relative to the node they belong to, so moving a node moves them at once; Godot bakes again
//! a moment after the text changes. Drag the gizmo's arrows to move a node along an axis, or the node itself to
//! move it over the ground; drag empty space to orbit, the right or middle button (or Shift) to pan, the wheel
//! to zoom, F to frame.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use bf_core::godot::{self as gd, Baked, Camera, Family, M34, Scene, SceneLayout};
use gpui::{AnyElement, Bounds, Context, Hsla, MouseDownEvent, Pixels, RenderImage, Window, div, prelude::*, px};

use super::{Drag, DragKind, GodotDesigner, GodotEvent, rgba};
use crate::theme::Theme;

/// The last picture: what it was drawn from, and which node each of its pixels shows.
#[derive(Default)]
pub(super) struct Cache {
    key: Option<Key>,
    image: Option<Arc<RenderImage>>,
    /// Pictures replaced since the last paint, to free on the GPU.
    stale: Vec<Arc<RenderImage>>,
    ids: Vec<u32>,
    w: usize,
    h: usize,
    scale: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    scene: usize,
    layout: usize,
    bake: usize,
    cam: Camera,
    w: usize,
    h: usize,
    selected: u32,
    style: [u32; 6],
}

fn to_rgba(c: Hsla) -> u32 {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (b(c.r) << 24) | (b(c.g) << 16) | (b(c.b) << 8) | b(c.a)
}

/// The gizmo on screen: its origin, the ends of its arrows, its origin in the world, its arrows' world length.
type Gizmo = ((f32, f32), [(f32, f32); 3], [f32; 3], f32);

/// How far the gizmo's arrows reach on screen.
const GIZMO: f32 = 80.0;
const AXIS: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

/// Distance from p to the segment a-b.
fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    ((p.0 - a.0 - dx * t).powi(2) + (p.1 - a.1 - dy * t).powi(2)).sqrt()
}

impl GodotDesigner {
    /// The canvas's size in pixels (before it's painted: a guess).
    fn size3(&self) -> (f32, f32) {
        self.canvas.get().map_or((800.0, 600.0), |b| (f32::from(b.size.width), f32::from(b.size.height)))
    }

    /// The nodes' meshes to draw: Godot's bake for the nodes it covers, ByteForge's own for the rest (nodes added
    /// since), each placed by its node's transform as the text has it now.
    fn items3<'a>(scene: &Scene, lay: &'a SceneLayout, baked: Option<&'a [Baked]>) -> (Vec<gd::Item<'a>>, HashSet<usize>) {
        let by_path: HashMap<&str, usize> = scene.nodes.iter().enumerate().map(|(i, n)| (n.path.as_str(), i)).collect();
        let mut items = Vec::new();
        let mut covered = HashSet::new();
        let place = |node: usize| match gd::global3(lay, node) {
            Some(g) => Some(g),
            // Not a 3D node (meshes under it are placed from the world's origin)... or a hidden one.
            None => (gd::family(scene.nodes[node].ty.as_deref().unwrap_or("Node")) == Family::Node).then_some(M34::IDENTITY),
        };
        for p in baked.unwrap_or_default() {
            let Some(&node) = by_path.get(p.path.as_str()) else { continue };
            covered.insert(node);
            if let Some(xf) = place(node) {
                items.push(gd::Item { verts: &p.verts, indices: &p.indices, xf, color: p.color, id: node as u32 + 1, wire: false });
            }
        }
        for p in &lay.parts {
            if p.wire || !covered.contains(&p.node) {
                if let Some(xf) = place(p.node) {
                    items.push(gd::Item { verts: &p.verts, indices: &p.indices, xf, color: p.color, id: p.node as u32 + 1, wire: p.wire });
                }
                covered.insert(p.node);
            }
        }
        (items, covered)
    }

    /// 3D nodes without anything to draw (lights, cameras, markers, empty leaves): shown as markers.
    fn markers3(&self, scene: &Scene, covered: &HashSet<usize>) -> Vec<(usize, [f32; 3])> {
        let mut out = Vec::new();
        for (node, g) in &self.layout.globals {
            if covered.contains(node) || *node >= scene.nodes.len() {
                continue;
            }
            let plain = scene.nodes[*node].ty.as_deref() == Some("Node3D");
            if !plain || scene.children(*node).next().is_none() {
                out.push((*node, g.apply([0.0; 3])));
            }
        }
        out.sort_by_key(|m| m.0);
        out
    }

    /// The selected node's gizmo on screen: its origin and the ends of its X, Y and Z arrows.
    fn gizmo3(&self) -> Option<Gizmo> {
        let node = self.selected()?;
        let o = gd::global3(&self.layout, node)?.apply([0.0; 3]);
        let (w, h) = self.size3();
        let (x, y, z) = self.cam.project(o, w, h)?;
        let len = GIZMO * z / self.cam.focal(h);
        let end = |i: usize| self.cam.project(add(o, AXIS[i], len), w, h).map(|(x, y, _)| (x, y));
        Some(((x, y), [end(0)?, end(1)?, end(2)?], o, len))
    }

    /// What's at a point of the canvas: a marker, else the node whose geometry shows there.
    pub(super) fn pick3(&self, x: f32, y: f32) -> Option<usize> {
        let scene = self.scene.as_ref()?;
        let (w, h) = self.size3();
        let (_, covered) = Self::items3(scene, &self.layout, self.baked.as_deref().map(|b| b.as_slice()));
        for (node, at) in self.markers3(scene, &covered) {
            if let Some((mx, my, _)) = self.cam.project(at, w, h)
                && (mx - x).abs() <= 7.0
                && (my - y).abs() <= 7.0
            {
                return Some(node);
            }
        }
        let c = self.view3.borrow();
        let (px, py) = ((x * c.scale) as usize, (y * c.scale) as usize);
        (px < c.w && py < c.h).then(|| c.ids[py * c.w + px]).filter(|&id| id > 0).map(|id| id as usize - 1)
    }

    /// Where a canvas point is on the ground (for things dropped from the explorer).
    pub(super) fn ground3(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (w, h) = self.size3();
        self.cam.ground(x, y, w, h, 0.0)
    }

    pub(super) fn mouse_down3(&mut self, event: &MouseDownEvent, start: (f32, f32), cx: &mut Context<Self>) {
        let Some(b) = self.canvas.get() else { return };
        let (x, y) = (f32::from(event.position.x - b.origin.x), f32::from(event.position.y - b.origin.y));
        let pan = event.button != gpui::MouseButton::Left || event.modifiers.shift;
        if pan {
            self.drag = Some(Drag { kind: DragKind::Pan3 { target: self.cam.target }, start, moved: false });
            return;
        }
        let Some(scene) = self.scene.clone() else { return };
        // The gizmo's arrows first.
        if let Some((o, ends, origin, _)) = self.gizmo3()
            && let Some(axis) = (0..3).filter(|&i| to_segment((x, y), o, ends[i]) < 8.0).min_by(|&a, &b| to_segment((x, y), o, ends[a]).total_cmp(&to_segment((x, y), o, ends[b])))
            && let Some(node) = self.selected()
        {
            self.drag = Some(Drag { kind: DragKind::Move3 { node, axis: Some(axis), origin, scene, base: self.layout.clone() }, start, moved: false });
            return;
        }
        match self.pick3(x, y) {
            Some(node) => {
                self.select(Some(node), cx);
                if event.click_count >= 2 {
                    if let Some(res) = scene.instance_path(node).or_else(|| scene.script_path(node)) {
                        self.open_res(&res, cx);
                    }
                    return;
                }
                let origin = gd::global3(&self.layout, node).map_or([0.0; 3], |g| g.apply([0.0; 3]));
                self.drag = Some(Drag { kind: DragKind::Move3 { node, axis: None, origin, scene, base: self.layout.clone() }, start, moved: false });
            }
            None => {
                self.select(None, cx);
                self.drag = Some(Drag { kind: DragKind::Orbit { yaw: self.cam.yaw, pitch: self.cam.pitch }, start, moved: false });
            }
        }
        cx.notify();
    }

    /// The world move of a Move3 drag from `start` to `now` (window pixels): along the axis, where the mouse's
    /// ray passes nearest it; else over the horizontal plane through the node.
    fn move_delta3(&self, axis: Option<usize>, origin: [f32; 3], start: (f32, f32), now: (f32, f32)) -> Option<[f32; 3]> {
        let b = self.canvas.get()?;
        let (w, h) = self.size3();
        let local = |p: (f32, f32)| (p.0 - f32::from(b.origin.x), p.1 - f32::from(b.origin.y));
        let (a, c) = (local(start), local(now));
        match axis {
            Some(i) => {
                let along = |p: (f32, f32)| {
                    let (o, d) = self.cam.ray(p.0, p.1, w, h);
                    let ax = AXIS[i];
                    let w0 = [origin[0] - o[0], origin[1] - o[1], origin[2] - o[2]];
                    let dot = |u: [f32; 3], v: [f32; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
                    let (bb, cc, dd, ee) = (dot(ax, d), dot(d, d), dot(ax, w0), dot(d, w0));
                    let den = cc - bb * bb;
                    // Looking straight along the axis: no way to tell how far.
                    (den.abs() > 1e-6).then(|| (bb * ee - cc * dd) / den)
                };
                Some(add([0.0; 3], AXIS[i], along(c)? - along(a)?))
            }
            None => {
                let p0 = self.cam.ground(a.0, a.1, w, h, origin[1])?;
                let p1 = self.cam.ground(c.0, c.1, w, h, origin[1])?;
                Some([p1[0] - p0[0], 0.0, p1[2] - p0[2]])
            }
        }
    }

    pub(super) fn mouse_move3(&mut self, now: (f32, f32), cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        let (dx, dy) = (now.0 - drag.start.0, now.1 - drag.start.1);
        match &drag.kind {
            DragKind::Orbit { yaw, pitch } => {
                self.cam.yaw = yaw - dx * 0.008;
                self.cam.pitch = (pitch + dy * 0.008).clamp(-1.55, 1.55);
            }
            DragKind::Pan3 { target } => {
                let (r, u, _) = self.cam.axes();
                let k = self.cam.dist / self.cam.focal(self.size3().1);
                self.cam.target = add(add(*target, r, -dx * k), u, dy * k);
            }
            DragKind::Move3 { node, axis, origin, scene, base } => {
                let (node, scene, base) = (*node, scene.clone(), base.clone());
                if let Some(delta) = self.move_delta3(*axis, *origin, drag.start, now) {
                    let changes = gd::move3d_changes(&scene, &base, node, delta, self.snap.then_some(0.25));
                    let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                    self.preview = Scene::parse(&scene.set_props(node, &refs)).ok().map(Rc::new);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn mouse_up3(&mut self, drag: Drag, now: (f32, f32), cx: &mut Context<Self>) {
        self.preview = None;
        if let DragKind::Move3 { node, axis, origin, .. } = drag.kind
            && drag.moved
            && let Some(delta) = self.move_delta3(axis, origin, drag.start, now)
        {
            let snap = self.snap.then_some(0.25);
            let layout = self.layout.clone();
            self.change(cx, |s| {
                let changes = gd::move3d_changes(s, &layout, node, delta, snap);
                let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                Ok((s.set_props(node, &refs), Some(node)))
            });
        }
        cx.notify();
    }

    pub(super) fn zoom3(&mut self, dy: f32, cx: &mut Context<Self>) {
        self.cam.dist = (self.cam.dist * (1.0 - dy / 500.0).clamp(0.5, 2.0)).clamp(0.05, 20000.0);
        cx.notify();
    }

    /// Arrow keys: the node moves over the ground, the way the camera faces (0.1 m, 1 m with Ctrl).
    pub(super) fn nudge3(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Some(node) = self.selected() else { return };
        let (r, _, f) = self.cam.axes();
        let flat = |v: [f32; 3]| {
            let l = (v[0] * v[0] + v[2] * v[2]).sqrt().max(1e-6);
            [v[0] / l, 0.0, v[2] / l]
        };
        let step = if dx.abs().max(dy.abs()) > 1.0 { 1.0 } else { 0.1 };
        let delta = add(add([0.0; 3], flat(r), dx.signum() * step * (dx != 0.0) as i32 as f32), flat(f), -dy.signum() * step * (dy != 0.0) as i32 as f32);
        let layout = self.layout.clone();
        self.change(cx, |s| {
            let changes = gd::move3d_changes(s, &layout, node, delta, None);
            let refs: Vec<(&str, Option<String>)> = changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            Ok((s.set_props(node, &refs), Some(node)))
        });
    }

    /// Turns the camera to the scene (or the selection, with `selection`) so it fills the view.
    pub(super) fn frame3(&mut self, selection: bool) {
        let Some(scene) = self.scene.clone() else { return };
        let (items, _) = Self::items3(&scene, &self.layout, self.baked.as_deref().map(|b| b.as_slice()));
        let pick = selection.then(|| self.selected()).flatten();
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut grow = |p: [f32; 3]| {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        };
        for it in items.iter().filter(|it| pick.is_none_or(|n| it.id == n as u32 + 1)) {
            // A sample of the vertices is enough for a frame.
            for v in it.verts.iter().step_by((it.verts.len() / 64).max(1)) {
                grow(it.xf.apply(*v));
            }
        }
        for (node, g) in &self.layout.globals {
            if pick.is_none_or(|n| n == *node) {
                grow(g.apply([0.0; 3]));
            }
        }
        if lo[0] > hi[0] {
            self.cam.target = [0.0; 3];
            self.cam.dist = 10.0;
        } else {
            let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            let radius = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() / 2.0;
            self.cam.target = center;
            self.cam.dist = (radius.max(0.5) / (self.cam.fov / 2.0).tan() * 1.15).clamp(0.5, 20000.0);
        }
        self.fit_pending = false;
    }

    // ───────────── Godot's bake ─────────────

    /// Where the scene's copy for Godot goes (the project's .godot folder, which projects don't commit).
    fn bake_file(&self) -> Option<PathBuf> {
        use std::hash::{Hash, Hasher};
        let project = self.project.as_ref()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.path.hash(&mut h);
        let stem = self.path.file_stem()?.to_string_lossy();
        Some(project.join(".godot").join("byteforge").join(format!("{stem}-{:08x}.tscn", h.finish() as u32)))
    }

    /// A bake left from before (the scene opened again): shown until the new one comes.
    pub(super) fn load_old_bake(&mut self) {
        if let Some(bytes) = self.bake_file().and_then(|f| std::fs::read(f.with_extension("bake")).ok())
            && let Ok(parts) = gd::read_bake(&bytes)
        {
            self.baked = Some(Rc::new(parts));
        }
    }

    /// Asks Godot (through the module) for the scene's meshes a moment after the text stops changing.
    pub(super) fn maybe_bake(&mut self, cx: &mut Context<Self>) {
        if self.bake_task.is_some() || self.drag.is_some() || self.error.is_some() || self.scene.is_none() || self.bake_text == self.last_text {
            return;
        }
        let Some(file) = self.bake_file() else {
            self.bake_status = Some(("No project.godot above the scene: only what the file describes is drawn.".into(), true));
            return;
        };
        let text = self.last_text.clone();
        self.bake_text = text.clone();
        self.bake_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let current = this.update(cx, |d, _| d.last_text == text && d.drag.is_none()).unwrap_or(false);
            if !current {
                let _ = this.update(cx, |d, cx| {
                    d.bake_task = None;
                    d.bake_text.clear();
                    cx.notify();
                });
                return;
            }
            let (bake, err) = (file.with_extension("bake"), file.with_extension("err"));
            let written = std::fs::create_dir_all(file.parent().unwrap_or(&file)).and_then(|_| std::fs::write(&file, &text));
            if let Err(e) = written {
                let _ = this.update(cx, |d, cx| {
                    d.bake_task = None;
                    d.bake_status = Some((format!("Couldn't write the scene for Godot: {e}"), true));
                    cx.notify();
                });
                return;
            }
            let _ = std::fs::remove_file(&bake);
            let _ = std::fs::remove_file(&err);
            let _ = this.update(cx, |d, cx| {
                d.bake_status = Some(("Godot is building the scene…".into(), false));
                cx.emit(GodotEvent::Bake(file.clone()));
                cx.notify();
            });
            let started = SystemTime::now();
            let mut result: Option<Result<Vec<Baked>, String>> = None;
            while started.elapsed().unwrap_or_default() < Duration::from_secs(180) {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if let Ok(message) = std::fs::read_to_string(&err) {
                    result = Some(Err(message));
                    break;
                }
                if bake.exists() {
                    let path = bake.clone();
                    result = Some(cx.background_spawn(async move { std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| gd::read_bake(&b)) }).await);
                    break;
                }
                // Closed, or another bake asked for meanwhile: stop waiting.
                if this.update(cx, |d, _| d.bake_text != text).unwrap_or(true) {
                    return;
                }
            }
            let _ = this.update(cx, |d, cx| {
                d.bake_task = None;
                match result {
                    Some(Ok(parts)) => {
                        d.baked = Some(Rc::new(parts));
                        d.bake_status = None;
                    }
                    Some(Err(e)) => d.bake_status = Some((e, true)),
                    None => d.bake_status = Some(("Godot took too long to build the scene.".into(), true)),
                }
                cx.notify();
            });
        }));
    }

    /// No module took the bake: say so (only what the file describes is drawn).
    pub fn bake_unavailable(&mut self, cx: &mut Context<Self>) {
        self.bake_task = None;
        self.bake_status = Some(("The Godot module isn't running: only what the file describes is drawn.".into(), true));
        cx.notify();
    }

    // ───────────── drawing ─────────────

    pub(super) fn render_view3d(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::global(cx);
        let Some(scene) = self.preview.clone().or_else(|| self.scene.clone()) else { return div().into_any_element() };
        let style = gd::Style {
            sky_top: to_rgba(t.c_or("godotDesigner.skyTop", 0x34465aff)),
            sky_bottom: to_rgba(t.c_or("godotDesigner.skyBottom", 0x5d6b78ff)),
            grid: to_rgba(t.c_or("godotDesigner.grid3d", 0xffffff24)),
            axis_x: to_rgba(t.c_or("godotDesigner.axisX", 0xe0505aff)),
            axis_z: to_rgba(t.c_or("godotDesigner.axisZ", 0x5a8ae6ff)),
            selection: to_rgba(super::color(&t, "godotDesigner.selection", "focusBorder")),
        };
        let lay = self.layout.clone();
        let baked = self.baked.clone();
        let (_, covered) = Self::items3(&scene, &lay, baked.as_deref().map(|b| b.as_slice()));
        let markers = self.markers3(&scene, &covered);
        let selected = self.selected();
        let gizmo = self.gizmo3();
        let cam = self.cam;
        let cache = self.view3.clone();
        let cache_paint = self.view3.clone();
        let canvas_cell = self.canvas.clone();
        let marker_color = rgba(to_rgba(t.c_or("godotDesigner.marker", 0xe0c050ff)));
        let sel_color = rgba(style.selection);
        let axis_colors = [rgba(style.axis_x), rgba(to_rgba(t.c_or("godotDesigner.axisY", 0x6cc860ff))), rgba(style.axis_z)];
        let label = selected.and_then(|n| scene.nodes.get(n)).map(|n| n.name.clone());
        let painter = gpui::canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                canvas_cell.set(Some(bounds));
                let scale = window.scale_factor();
                let (w, h) = ((f32::from(bounds.size.width) * scale) as usize, (f32::from(bounds.size.height) * scale) as usize);
                let key = Key {
                    scene: Rc::as_ptr(&scene) as usize,
                    layout: Rc::as_ptr(&lay) as usize,
                    bake: baked.as_ref().map_or(0, |b| Rc::as_ptr(b) as usize),
                    cam,
                    w,
                    h,
                    selected: selected.map_or(0, |n| n as u32 + 1),
                    style: [style.sky_top, style.sky_bottom, style.grid, style.axis_x, style.axis_z, style.selection],
                };
                let mut c = cache.borrow_mut();
                if c.key != Some(key) && w > 0 && h > 0 {
                    let (items, _) = Self::items3(&scene, &lay, baked.as_deref().map(|b| b.as_slice()));
                    let img = gd::render(&items, &cam, w, h, &style, key.selected);
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, img.bgra) {
                        let picture = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                        if let Some(old) = c.image.replace(picture) {
                            c.stale.push(old);
                        }
                    }
                    c.ids = img.ids;
                    (c.w, c.h, c.scale) = (w, h, scale);
                    c.key = Some(key);
                }
                bounds
            },
            move |_, bounds, window, _| {
                let mut c = cache_paint.borrow_mut();
                for old in std::mem::take(&mut c.stale) {
                    let _ = window.drop_image(old);
                }
                if let Some(image) = c.image.clone() {
                    let _ = window.paint_image(bounds, gpui::Corners::default(), image, 0, false);
                }
                drop(c);
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let at = |x: f32, y: f32| bounds.origin + gpui::point(px(x), px(y));
                let diamond = |window: &mut Window, (x, y): (f32, f32), r: f32, color: Hsla| {
                    let mut b = gpui::PathBuilder::fill();
                    b.add_polygon(&[at(x, y - r), at(x + r, y), at(x, y + r), at(x - r, y)], true);
                    if let Ok(p) = b.build() {
                        window.paint_path(p, color);
                    }
                };
                for (node, p) in &markers {
                    if let Some((x, y, _)) = cam.project(*p, w, h) {
                        let on = Some(*node) == selected;
                        diamond(window, (x, y), if on { 6.0 } else { 4.5 }, if on { sel_color } else { marker_color });
                    }
                }
                if let Some((o, ends, _, _)) = gizmo {
                    for (i, end) in ends.iter().enumerate() {
                        let mut b = gpui::PathBuilder::stroke(px(3.0));
                        b.add_polygon(&[at(o.0, o.1), at(end.0, end.1)], false);
                        if let Ok(p) = b.build() {
                            window.paint_path(p, axis_colors[i]);
                        }
                        diamond(window, *end, 6.0, axis_colors[i]);
                    }
                    diamond(window, o, 4.0, sel_color);
                }
            },
        )
        .absolute()
        .inset_0();
        let name = match (label, gizmo) {
            (Some(label), Some((o, _, _, _))) => Some(
                div().absolute().left(px(o.0 + 10.0)).top(px(o.1 + 6.0)).px_1().rounded(px(3.0)).bg(t.c_or("godotDesigner.labelBackground", 0x000000a0)).text_color(t.c_or("godotDesigner.labelForeground", 0xffffffff)).text_size(px(11.0)).whitespace_nowrap().child(label),
            ),
            _ => None,
        };
        div().id("godot-view").debug_selector(|| "godot-view".into()).absolute().inset_0().overflow_hidden().child(painter).children(name).into_any_element()
    }
}
