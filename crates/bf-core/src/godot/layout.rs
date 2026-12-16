//! Where a scene's nodes are, drawn flat: 2D nodes and UI as Godot places them (transforms, anchors and
//! offsets, containers), 3D nodes seen from the top, the front or the side. Each node becomes outlines and
//! fills, a picture, text or a marker; the designer draws them and hit-tests them, and turns drags back into
//! property changes ([`move_changes`], [`resize_changes`]). Instanced scenes are drawn with their content.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{Family, Scene, Section, Value, family, fmt_float, fmt_num, fmt_vec2, fmt_vec3, inherits, is_container, res_to_path};

/// Canvas units per meter in the 3D views.
pub const UNITS_PER_METER: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View3 {
    Top,
    Front,
    Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    TwoD,
    ThreeD(View3),
    /// The 3D view with a camera: the layout gives each node's transform and its solid geometry ([`Part`]).
    Perspective,
}

/// A node's solid geometry for the 3D view, in the coordinates of `node`: the node of the scene file it belongs
/// to (an instanced scene's insides belong to the instance), so it moves with that node.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub node: usize,
    /// 0xRRGGBBAA.
    pub color: u32,
    pub verts: Vec<[f32; 3]>,
    /// Triangles (three per), into `verts`; empty: `verts` are the triangles.
    pub indices: Vec<u32>,
    /// Drawn as lines (collision shapes).
    pub wire: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }

    fn of_points(pts: impl IntoIterator<Item = (f32, f32)>) -> Option<Rect> {
        let mut it = pts.into_iter();
        let (x0, y0) = it.next()?;
        let (mut a, mut b, mut c, mut d) = (x0, y0, x0, y0);
        for (x, y) in it {
            a = a.min(x);
            b = b.min(y);
            c = c.max(x);
            d = d.max(y);
        }
        Some(Rect::new(a, b, c - a, d - b))
    }

    pub fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, (self.x + self.w).max(o.x + o.w) - x, (self.y + self.h).max(o.y + o.h) - y)
    }
}

/// Outlines (closed rings or open lines) with a fill and a stroke (0xRRGGBBAA).
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub rings: Vec<Vec<(f32, f32)>>,
    pub closed: bool,
    pub fill: Option<u32>,
    pub stroke: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub rect: Rect,
    pub size: f32,
    pub color: u32,
    /// 0 left, 1 center, 2 right.
    pub align: u8,
    /// 0 top, 1 center, 2 bottom.
    pub valign: u8,
}

/// What one node draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    /// The node it selects: itself, or the instance its scene is drawn for.
    pub node: usize,
    /// Part of an instanced scene (not a node of this file).
    pub inner: bool,
    pub shapes: Vec<Shape>,
    pub image: Option<(PathBuf, Rect)>,
    pub text: Option<Text>,
    /// A node with no size (a Node2D, a light, a marker): where it is.
    pub marker: Option<(f32, f32)>,
    /// Its extent, for the selection frame.
    pub bounds: Rect,
    /// 3D: the depth it's sorted by (nearer the viewer draws later).
    depth: f32,
}

impl Drawn {
    fn new(node: usize, inner: bool) -> Drawn {
        Drawn { node, inner, shapes: Vec::new(), image: None, text: None, marker: None, bounds: Rect::default(), depth: 0.0 }
    }

    fn finish(mut self) -> Option<Drawn> {
        let pts = self.shapes.iter().flat_map(|s| s.rings.iter().flatten().copied()).chain(self.marker).chain(self.image.iter().flat_map(|(_, r)| [(r.x, r.y), (r.x + r.w, r.y + r.h)])).chain(self.text.iter().flat_map(|t| [(t.rect.x, t.rect.y), (t.rect.x + t.rect.w, t.rect.y + t.rect.h)]));
        self.bounds = Rect::of_points(pts)?;
        Some(self)
    }
}

/// How a node's own coordinates relate to the canvas, for turning drags into its properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    /// 2D: the parent's transform (canvas = parent * local).
    Two(Affine),
    /// A Control: its parent's transform, its rect in the parent, and whether a container places it.
    Control { parent: Affine, rect: Rect, in_container: bool },
    /// 3D: the parent's transform.
    Three(M34),
}

/// Everything the layout needs from outside: the files of the project and how wide text is.
pub struct Ctx<'a> {
    pub project: Option<&'a Path>,
    pub viewport: (f32, f32),
    /// Text's width at a font size.
    pub measure: &'a dyn Fn(&str, f32) -> f32,
    /// A project file's text by its `res://` path (cached by the caller).
    pub read: &'a dyn Fn(&str) -> Option<String>,
    /// A picture's size in pixels.
    pub image_size: &'a dyn Fn(&Path) -> Option<(f32, f32)>,
}

#[derive(Default)]
pub struct SceneLayout {
    /// In drawing order.
    pub items: Vec<Drawn>,
    pub frames: HashMap<usize, Frame>,
    /// Where the nodes are, together.
    pub extent: Option<Rect>,
    /// [`Mode::Perspective`]: the solid geometry.
    pub parts: Vec<Part>,
    /// The global transform of every 3D node of the scene file.
    pub globals: HashMap<usize, M34>,
}

impl SceneLayout {
    /// The node drawn at a point (`tol`: how near a marker counts, in canvas units).
    pub fn hit(&self, x: f32, y: f32, tol: f32) -> Option<usize> {
        for d in self.items.iter().rev() {
            if let Some((mx, my)) = d.marker
                && (mx - x).abs() <= tol
                && (my - y).abs() <= tol
            {
                return Some(d.node);
            }
            if d.image.as_ref().is_some_and(|(_, r)| r.contains(x, y)) || d.text.as_ref().is_some_and(|t| t.rect.contains(x, y)) {
                return Some(d.node);
            }
            for s in &d.shapes {
                for ring in &s.rings {
                    if s.closed && s.fill.is_some() && point_in(ring, x, y) {
                        return Some(d.node);
                    }
                    if near_outline(ring, s.closed, x, y, tol * 0.6) {
                        return Some(d.node);
                    }
                }
            }
        }
        None
    }

    /// The selection frame of a node: everything it draws (with its instanced content).
    pub fn bounds_of(&self, node: usize) -> Option<Rect> {
        self.items.iter().filter(|d| d.node == node).map(|d| d.bounds).reduce(|a, b| a.union(&b))
    }
}

fn point_in(ring: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let (xi, yi) = ring[i];
        let (xj, yj) = ring[(i + n - 1) % n];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
    }
    inside
}

fn near_outline(ring: &[(f32, f32)], closed: bool, x: f32, y: f32, tol: f32) -> bool {
    let n = ring.len();
    let segs = if closed { n } else { n.saturating_sub(1) };
    (0..segs).any(|i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, py) = (a.0 + t * dx - x, a.1 + t * dy - y);
        px * px + py * py <= tol * tol
    })
}

// ───────────── math ─────────────

/// A 2D transform: x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn apply(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    pub fn then(&self, local: &Affine) -> Affine {
        Affine {
            a: self.a * local.a + self.c * local.b,
            b: self.b * local.a + self.d * local.b,
            c: self.a * local.c + self.c * local.d,
            d: self.b * local.c + self.d * local.d,
            e: self.a * local.e + self.c * local.f + self.e,
            f: self.b * local.e + self.d * local.f + self.f,
        }
    }

    fn translate(x: f32, y: f32) -> Affine {
        Affine { e: x, f: y, ..Affine::IDENTITY }
    }

    /// The linear part applied backwards (a canvas offset → a local one).
    pub fn unapply_vector(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-9 {
            return (x, y);
        }
        ((self.d * x - self.c * y) / det, (-self.b * x + self.a * y) / det)
    }

    pub fn unapply(&self, (x, y): (f32, f32)) -> (f32, f32) {
        self.unapply_vector((x - self.e, y - self.f))
    }

    fn axis_aligned(&self) -> bool {
        self.b.abs() < 1e-4 && self.c.abs() < 1e-4 && self.a > 0.0 && self.d > 0.0
    }
}

/// A 3D transform: a basis (rows) and an origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct M34 {
    pub m: [[f32; 3]; 3],
    pub o: [f32; 3],
}

impl M34 {
    pub const IDENTITY: M34 = M34 { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], o: [0.0; 3] };

    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.apply_vector(p);
        [v[0] + self.o[0], v[1] + self.o[1], v[2] + self.o[2]]
    }

    pub fn apply_vector(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2], m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2], m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2]]
    }

    pub fn then(&self, l: &M34) -> M34 {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|k| self.m[i][k] * l.m[k][j]).sum();
            }
        }
        M34 { m, o: self.apply(l.o) }
    }

    /// The basis applied backwards (a world offset → a local one).
    pub fn unapply_vector(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        if det.abs() < 1e-9 {
            return v;
        }
        let inv = [
            [(m[1][1] * m[2][2] - m[1][2] * m[2][1]) / det, (m[0][2] * m[2][1] - m[0][1] * m[2][2]) / det, (m[0][1] * m[1][2] - m[0][2] * m[1][1]) / det],
            [(m[1][2] * m[2][0] - m[1][0] * m[2][2]) / det, (m[0][0] * m[2][2] - m[0][2] * m[2][0]) / det, (m[0][2] * m[1][0] - m[0][0] * m[1][2]) / det],
            [(m[1][0] * m[2][1] - m[1][1] * m[2][0]) / det, (m[0][1] * m[2][0] - m[0][0] * m[2][1]) / det, (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / det],
        ];
        [inv[0][0] * v[0] + inv[0][1] * v[1] + inv[0][2] * v[2], inv[1][0] * v[0] + inv[1][1] * v[1] + inv[1][2] * v[2], inv[2][0] * v[0] + inv[2][1] * v[1] + inv[2][2] * v[2]]
    }

    pub fn unapply(&self, p: [f32; 3]) -> [f32; 3] {
        self.unapply_vector([p[0] - self.o[0], p[1] - self.o[1], p[2] - self.o[2]])
    }
}

/// A world point seen from a view: canvas x, canvas y, and its depth toward the viewer.
pub fn project(view: View3, p: [f32; 3]) -> (f32, f32, f32) {
    let u = UNITS_PER_METER;
    match view {
        View3::Top => (p[0] * u, p[2] * u, p[1]),
        View3::Front => (p[0] * u, -p[1] * u, p[2]),
        View3::Side => (-p[2] * u, -p[1] * u, p[0]),
    }
}

/// A canvas offset in a view as a world offset (in the view's plane).
pub fn unproject_vector(view: View3, dx: f32, dy: f32) -> [f32; 3] {
    let u = UNITS_PER_METER;
    match view {
        View3::Top => [dx / u, 0.0, dy / u],
        View3::Front => [dx / u, -dy / u, 0.0],
        View3::Side => [0.0, -dy / u, -dx / u],
    }
}

fn hull(mut pts: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut lower: Vec<(f32, f32)> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<(f32, f32)> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn circle(cx: f32, cy: f32, r: f32, n: usize) -> Vec<(f32, f32)> {
    (0..n).map(|i| {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        (cx + r * a.cos(), cy + r * a.sin())
    }).collect()
}

fn ring3(y: f32, r: f32) -> Vec<[f32; 3]> {
    (0..16).map(|i| {
        let a = i as f32 / 16.0 * std::f32::consts::TAU;
        [r * a.cos(), y, r * a.sin()]
    }).collect()
}

fn box3(sx: f32, sy: f32, sz: f32) -> Vec<[f32; 3]> {
    let (x, y, z) = (sx / 2.0, sy / 2.0, sz / 2.0);
    let mut v = Vec::with_capacity(8);
    for a in [-x, x] {
        for b in [-y, y] {
            for c in [-z, z] {
                v.push([a, b, c]);
            }
        }
    }
    v
}

// ───────────── reading properties ─────────────

/// A node's properties: its own section, with an instanced scene's root under it (`over` wins).
#[derive(Clone, Copy)]
struct Src<'a> {
    scene: &'a Scene,
    node: usize,
    /// The instancing node's section (in the outer scene) whose properties override this root's.
    over: Option<(&'a Scene, &'a Section)>,
}

impl<'a> Src<'a> {
    /// The value and the scene its resources resolve in.
    fn get(&self, key: &str) -> Option<(Value, &'a Scene)> {
        if let Some((outer, sec)) = self.over
            && let Some(v) = sec.value(key)
        {
            return Some((v, outer));
        }
        Some((self.scene.value(self.node, key)?, self.scene))
    }

    fn num(&self, key: &str, d: f32) -> f32 {
        self.get(key).and_then(|(v, _)| v.num()).map_or(d, |n| n as f32)
    }

    fn vec2(&self, key: &str, d: (f32, f32)) -> (f32, f32) {
        self.get(key).and_then(|(v, _)| v.nums()).filter(|n| n.len() >= 2).map_or(d, |n| (n[0] as f32, n[1] as f32))
    }

    fn vec3(&self, key: &str, d: [f32; 3]) -> [f32; 3] {
        self.get(key).and_then(|(v, _)| v.nums()).filter(|n| n.len() >= 3).map_or(d, |n| [n[0] as f32, n[1] as f32, n[2] as f32])
    }

    fn text(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|(v, _)| v.str().map(str::to_owned))
    }

    fn bool(&self, key: &str, d: bool) -> bool {
        match self.get(key) {
            Some((Value::Bool(b), _)) => b,
            _ => d,
        }
    }

    /// A sub_resource the property points to (a shape, a mesh), with its scene.
    fn sub(&self, key: &str) -> Option<(&'a Section, &'a Scene)> {
        let (v, scene) = self.get(key)?;
        match v.resource()? {
            (false, id) => Some((scene.sub_resource(id)?, scene)),
            _ => None,
        }
    }

    /// The `res://` path a property's external resource has.
    fn ext_path(&self, key: &str) -> Option<String> {
        let (v, scene) = self.get(key)?;
        scene.ext_path(&v)
    }
}

fn sec_num(sec: &Section, key: &str, d: f32) -> f32 {
    sec.value(key).and_then(|v| v.num()).map_or(d, |n| n as f32)
}

fn sec_vec2(sec: &Section, key: &str, d: (f32, f32)) -> (f32, f32) {
    sec.value(key).and_then(|v| v.nums()).filter(|n| n.len() >= 2).map_or(d, |n| (n[0] as f32, n[1] as f32))
}

fn sec_vec3(sec: &Section, key: &str, d: [f32; 3]) -> [f32; 3] {
    sec.value(key).and_then(|v| v.nums()).filter(|n| n.len() >= 3).map_or(d, |n| [n[0] as f32, n[1] as f32, n[2] as f32])
}

fn sec_points(sec_or_val: Option<Value>) -> Vec<(f32, f32)> {
    sec_or_val.and_then(|v| v.nums()).map(|n| n.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0] as f32, c[1] as f32)).collect()).unwrap_or_default()
}

fn local2(s: &Src) -> Affine {
    if let Some((v, _)) = s.get("transform")
        && let Some(n) = v.nums().filter(|n| n.len() == 6)
    {
        return Affine { a: n[0] as f32, b: n[1] as f32, c: n[2] as f32, d: n[3] as f32, e: n[4] as f32, f: n[5] as f32 };
    }
    let (px, py) = s.vec2("position", (0.0, 0.0));
    let r = s.num("rotation", 0.0);
    let (sx, sy) = s.vec2("scale", (1.0, 1.0));
    let (sin, cos) = r.sin_cos();
    Affine { a: cos * sx, b: sin * sx, c: -sin * sy, d: cos * sy, e: px, f: py }
}

fn local3(s: &Src) -> M34 {
    if let Some((v, _)) = s.get("transform")
        && let Some(n) = v.nums().filter(|n| n.len() == 12)
    {
        let f = |i: usize| n[i] as f32;
        return M34 { m: [[f(0), f(1), f(2)], [f(3), f(4), f(5)], [f(6), f(7), f(8)]], o: [f(9), f(10), f(11)] };
    }
    let p = s.vec3("position", [0.0; 3]);
    let r = s.vec3("rotation", [0.0; 3]);
    let sc = s.vec3("scale", [1.0; 3]);
    // Godot's default rotation order: YXZ (R = Ry · Rx · Rz).
    let (sx, cx) = r[0].sin_cos();
    let (sy, cy) = r[1].sin_cos();
    let (sz, cz) = r[2].sin_cos();
    let rx = M34 { m: [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]], o: [0.0; 3] };
    let ry = M34 { m: [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]], o: [0.0; 3] };
    let rz = M34 { m: [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]], o: [0.0; 3] };
    let mut rot = ry.then(&rx).then(&rz);
    for row in &mut rot.m {
        for (j, v) in row.iter_mut().enumerate() {
            *v *= sc[j];
        }
    }
    rot.o = p;
    rot
}

// ───────────── UI sizes ─────────────

const FONT: f32 = 16.0;

fn font_size(s: &Src) -> f32 {
    s.num("theme_override_font_sizes/font_size", FONT)
}

fn line_height(size: f32) -> f32 {
    (size * 1.4375).round()
}

struct Walker<'a, 'c> {
    ctx: &'a Ctx<'c>,
    out: SceneLayout,
    mode: Mode,
    /// Scenes read for instances, by path (none: unreadable).
    scenes: HashMap<String, Option<Rc<Scene>>>,
    /// Where containers put their children: (scene, container, child) → the child's rect.
    container_rects: HashMap<(usize, usize, usize), Rect>,
    depth_left: usize,
}

impl Walker<'_, '_> {
    fn scene(&mut self, res: &str) -> Option<Rc<Scene>> {
        if !self.scenes.contains_key(res) {
            let s = (self.ctx.read)(res).and_then(|t| Scene::parse(&t).ok()).map(Rc::new);
            self.scenes.insert(res.to_owned(), s);
        }
        self.scenes.get(res).cloned().flatten()
    }

    /// The class of a node, looking into the scene it instances when it has no type.
    fn class_of(&mut self, scene: &Scene, node: usize) -> String {
        if let Some(t) = &scene.nodes[node].ty {
            return t.clone();
        }
        if self.depth_left > 0
            && let Some(p) = scene.instance_path(node)
            && let Some(inner) = self.scene(&p)
        {
            self.depth_left -= 1;
            let t = self.class_of(&inner, 0);
            self.depth_left += 1;
            return t;
        }
        "Node".into()
    }

    fn min_size(&mut self, s: &Src, class: &str) -> (f32, f32) {
        let (mw, mh) = s.vec2("custom_minimum_size", (0.0, 0.0));
        let (cw, ch) = self.content_min(s, class);
        (mw.max(cw), mh.max(ch))
    }

    fn content_min(&mut self, s: &Src, class: &str) -> (f32, f32) {
        let fs = font_size(s);
        let measure = |t: &str| t.lines().map(|l| (self.ctx.measure)(l, fs)).fold(0.0, f32::max);
        let text = s.text("text").unwrap_or_default();
        let lines = text.lines().count().max(1) as f32;
        if inherits(class, "Label") {
            return (measure(&text), lines * line_height(fs));
        }
        if inherits(class, "CheckBox") || inherits(class, "CheckButton") {
            return (measure(&text) + 32.0, line_height(fs) + 8.0);
        }
        if inherits(class, "OptionButton") {
            return (measure(&text) + 32.0, line_height(fs) + 8.0);
        }
        if inherits(class, "Button") || inherits(class, "LinkButton") {
            return (if text.is_empty() { 8.0 } else { measure(&text) + 8.0 }, line_height(fs) + 8.0);
        }
        match class {
            "LineEdit" | "SpinBox" => return (67.0, 31.0),
            "ProgressBar" => return (4.0, 27.0),
            "HSlider" => return (8.0, 16.0),
            "VSlider" => return (16.0, 8.0),
            "HSeparator" => return (0.0, 4.0),
            "VSeparator" => return (4.0, 0.0),
            "TextureRect" if s.num("expand_mode", 0.0) == 0.0 => {
                return s.ext_path("texture").and_then(|p| self.ctx.project.and_then(|pr| res_to_path(pr, &p))).and_then(|p| (self.ctx.image_size)(&p)).unwrap_or((0.0, 0.0));
            }
            _ => {}
        }
        if !is_container(class) {
            return (0.0, 0.0);
        }
        let kids = self.kid_mins(s);
        let sep = s.num("theme_override_constants/separation", 4.0);
        if let Some(vertical) = box_axis(s, class) {
            let n = kids.len() as f32;
            let along: f32 = kids.iter().map(|k| if vertical { k.1 } else { k.0 }).sum::<f32>() + sep * (n - 1.0).max(0.0);
            let across = kids.iter().map(|k| if vertical { k.0 } else { k.1 }).fold(0.0, f32::max);
            return if vertical { (across, along) } else { (along, across) };
        }
        if class == "GridContainer" {
            let cols = (s.num("columns", 1.0) as usize).max(1);
            let (cw, rh) = grid_sizes(&kids, cols);
            let hs = s.num("theme_override_constants/h_separation", 4.0);
            let vs = s.num("theme_override_constants/v_separation", 4.0);
            return (cw.iter().sum::<f32>() + hs * (cw.len() as f32 - 1.0).max(0.0), rh.iter().sum::<f32>() + vs * (rh.len() as f32 - 1.0).max(0.0));
        }
        let (ml, mt, mr, mb) = margins(s, class);
        let w = kids.iter().map(|k| k.0).fold(0.0, f32::max);
        let h = kids.iter().map(|k| k.1).fold(0.0, f32::max);
        (w + ml + mr, h + mt + mb)
    }

    /// The minimum sizes of a container's visible children.
    fn kid_mins(&mut self, s: &Src) -> Vec<(f32, f32)> {
        let kids: Vec<usize> = s.scene.children(s.node).collect();
        let mut out = Vec::new();
        for k in kids {
            let ks = Src { scene: s.scene, node: k, over: None };
            if !ks.bool("visible", true) {
                continue;
            }
            let class = self.class_of(s.scene, k);
            if family(&class) == Family::Control {
                out.push(self.min_size(&ks, &class));
            }
        }
        out
    }
}

fn box_axis(s: &Src, class: &str) -> Option<bool> {
    match class {
        "VBoxContainer" | "VFlowContainer" => Some(true),
        "HBoxContainer" | "HFlowContainer" => Some(false),
        "BoxContainer" => Some(s.bool("vertical", false)),
        _ => None,
    }
}

fn margins(s: &Src, class: &str) -> (f32, f32, f32, f32) {
    if class == "MarginContainer" {
        let m = |k: &str| s.num(&format!("theme_override_constants/margin_{k}"), 0.0);
        (m("left"), m("top"), m("right"), m("bottom"))
    } else {
        (0.0, 0.0, 0.0, 0.0)
    }
}

fn grid_sizes(kids: &[(f32, f32)], cols: usize) -> (Vec<f32>, Vec<f32>) {
    let rows = kids.len().div_ceil(cols);
    let mut cw = vec![0.0f32; cols.min(kids.len().max(1))];
    let mut rh = vec![0.0f32; rows];
    for (i, k) in kids.iter().enumerate() {
        cw[i % cols] = cw[i % cols].max(k.0);
        rh[i / cols] = rh[i / cols].max(k.1);
    }
    (cw, rh)
}

/// A container's child: its node, minimum size, horizontal and vertical size flags, and stretch ratio.
struct Kid(usize, (f32, f32), i32, i32, f32);

/// Where a child sits in its cell along one axis by its size flags (1 fill, 4 center, 8 end, 0 begin).
fn place(flags: i32, start: f32, space: f32, min: f32) -> (f32, f32) {
    if flags & 1 != 0 {
        (start, space)
    } else if flags & 4 != 0 {
        (start + (space - min) / 2.0, min)
    } else if flags & 8 != 0 {
        (start + space - min, min)
    } else {
        (start, min)
    }
}

/// Lays a scene out as seen in `mode`.
pub fn layout(scene: &Scene, mode: Mode, ctx: &Ctx) -> SceneLayout {
    let mut w = Walker { ctx, out: SceneLayout::default(), mode, scenes: HashMap::new(), container_rects: HashMap::new(), depth_left: 4 };
    let root = Src { scene, node: 0, over: None };
    let (vw, vh) = ctx.viewport;
    w.walk(root, 0, false, Parent { xf2: None, rect: Rect::new(0.0, 0.0, vw, vh), xf3: None, container: None });
    if let Mode::ThreeD(_) = mode {
        // Lower things first, so what's nearer the viewer is drawn over them.
        w.out.items.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    }
    w.out.extent = w.out.items.iter().map(|d| d.bounds).reduce(|a, b| a.union(&b));
    w.out
}

#[derive(Clone, Copy)]
struct Parent {
    /// The 2D transform children inherit (none: the 2D chain starts over, at the canvas origin).
    xf2: Option<Affine>,
    /// The rect a Control child is anchored in (in the parent's own coordinates).
    rect: Rect,
    xf3: Option<M34>,
    /// A container's layout for its child (the child's rect).
    container: Option<Rect>,
}

impl Walker<'_, '_> {
    /// Lays out `s` and its children. `owner`: the node of the outer scene this one is drawn for.
    fn walk(&mut self, outer: Src, owner: usize, inner: bool, parent: Parent) {
        // An instanced scene: its root stands in for this node, with this node's properties over its own.
        let instanced = (outer.scene.nodes[outer.node].instance.is_some() && self.depth_left > 0)
            .then(|| outer.scene.instance_path(outer.node))
            .flatten()
            .and_then(|p| self.scene(&p));
        let s = match &instanced {
            Some(sub) => Src { scene: sub, node: 0, over: Some((outer.scene, outer.scene.section(outer.node))) },
            None => outer,
        };
        if !s.bool("visible", true) {
            return;
        }
        let class = self.class_of(s.scene, s.node);
        let fam = family(&class);
        let mut next = Parent { xf2: None, rect: Rect::new(0.0, 0.0, self.ctx.viewport.0, self.ctx.viewport.1), xf3: None, container: None };
        let mut drawn = Drawn::new(owner, inner);
        match fam {
            Family::Node2D => {
                let p = parent.xf2.unwrap_or(Affine::IDENTITY);
                let g = p.then(&local2(&s));
                if !inner {
                    self.out.frames.insert(owner, Frame::Two(p));
                }
                if self.mode == Mode::TwoD {
                    self.draw2d(&s, &class, &g, &mut drawn);
                }
                next.xf2 = Some(g);
            }
            Family::Control => {
                let p = parent.xf2.unwrap_or(Affine::IDENTITY);
                let rect = match parent.container {
                    Some(r) => r,
                    None => self.anchored(&s, &class, parent.rect),
                };
                if !inner {
                    self.out.frames.insert(owner, Frame::Control { parent: p, rect, in_container: parent.container.is_some() });
                }
                let g = p.then(&Affine::translate(rect.x, rect.y));
                if self.mode == Mode::TwoD {
                    self.draw_control(&s, &class, &g, rect.w, rect.h, &mut drawn);
                }
                next.xf2 = Some(g);
                next.rect = Rect::new(0.0, 0.0, rect.w, rect.h);
                if is_container(&class) {
                    self.lay_container(&s, &class, rect.w, rect.h);
                }
            }
            Family::Node3D => {
                let p = parent.xf3.unwrap_or(M34::IDENTITY);
                let g = p.then(&local3(&s));
                if !inner {
                    self.out.frames.insert(owner, Frame::Three(p));
                    self.out.globals.insert(owner, g);
                }
                match self.mode {
                    Mode::ThreeD(view) => self.draw3d(&s, &class, &g, view, &mut drawn),
                    Mode::Perspective => self.solid3d(&s, &class, &g, owner),
                    Mode::TwoD => {}
                }
                next.xf3 = Some(g);
            }
            Family::Node => {
                // A CanvasLayer starts its own 2D space; other nodes break the chain like Godot does.
                if class == "CanvasLayer" {
                    let (ox, oy) = s.vec2("offset", (0.0, 0.0));
                    next.xf2 = Some(Affine::translate(ox, oy));
                }
            }
        }
        if let Some(d) = drawn.finish() {
            self.out.items.push(d);
        }
        // The instanced scene's own nodes, drawn as part of this one.
        if let Some(sub) = &instanced {
            self.depth_left -= 1;
            for k in sub.children(0).collect::<Vec<_>>() {
                let child_parent = self.child_parent(&s, &class, next, k);
                self.walk(Src { scene: sub, node: k, over: None }, owner, true, child_parent);
            }
            self.depth_left += 1;
        }
        for k in outer.scene.children(outer.node).collect::<Vec<_>>() {
            let child_owner = if inner { owner } else { k };
            let child_parent = self.child_parent(&outer, &class, next, k);
            self.walk(Src { scene: outer.scene, node: k, over: None }, child_owner, inner, child_parent);
        }
    }

    fn child_parent(&mut self, s: &Src, class: &str, next: Parent, k: usize) -> Parent {
        let mut p = next;
        if is_container(class) {
            p.container = self.container_rects.get(&(s.scene as *const Scene as usize, s.node, k)).copied();
        }
        p
    }

    fn anchored(&mut self, s: &Src, class: &str, pr: Rect) -> Rect {
        let a = |k: &str| s.num(k, 0.0);
        let mut l = pr.x + a("anchor_left") * pr.w + a("offset_left");
        let mut t = pr.y + a("anchor_top") * pr.h + a("offset_top");
        let mut r = pr.x + a("anchor_right") * pr.w + a("offset_right");
        let mut b = pr.y + a("anchor_bottom") * pr.h + a("offset_bottom");
        let (mw, mh) = self.min_size(s, class);
        if r - l < mw {
            match s.num("grow_horizontal", 1.0) as i32 {
                0 => l = r - mw,
                2 => {
                    let c = (l + r) / 2.0;
                    l = c - mw / 2.0;
                    r = c + mw / 2.0;
                }
                _ => r = l + mw,
            }
        }
        if b - t < mh {
            match s.num("grow_vertical", 1.0) as i32 {
                0 => t = b - mh,
                2 => {
                    let c = (t + b) / 2.0;
                    t = c - mh / 2.0;
                    b = c + mh / 2.0;
                }
                _ => b = t + mh,
            }
        }
        Rect::new(l, t, r - l, b - t)
    }

    /// Places a container's children (their rects, in the container's coordinates).
    fn lay_container(&mut self, s: &Src, class: &str, w: f32, h: f32) {
        let key = |k: usize| (s.scene as *const Scene as usize, s.node, k);
        let mut kids: Vec<Kid> = Vec::new();
        for k in s.scene.children(s.node).collect::<Vec<_>>() {
            let ks = Src { scene: s.scene, node: k, over: None };
            let kc = self.class_of(s.scene, k);
            if family(&kc) != Family::Control || !ks.bool("visible", true) {
                continue;
            }
            let min = self.min_size(&ks, &kc);
            kids.push(Kid(k, min, ks.num("size_flags_horizontal", 1.0) as i32, ks.num("size_flags_vertical", 1.0) as i32, ks.num("size_flags_stretch_ratio", 1.0)));
        }
        if let Some(vertical) = box_axis(s, class) {
            let sep = s.num("theme_override_constants/separation", 4.0);
            let space = if vertical { h } else { w };
            let mins: f32 = kids.iter().map(|k| if vertical { k.1.1 } else { k.1.0 }).sum::<f32>() + sep * (kids.len() as f32 - 1.0).max(0.0);
            let along_flag = |k: &Kid| if vertical { k.3 } else { k.2 };
            let ratio: f32 = kids.iter().filter(|k| along_flag(k) & 2 != 0).map(|k| k.4).sum();
            let extra = (space - mins).max(0.0);
            let mut at = if ratio > 0.0 {
                0.0
            } else {
                match s.num("alignment", 0.0) as i32 {
                    1 => extra / 2.0,
                    2 => extra,
                    _ => 0.0,
                }
            };
            for k in &kids {
                let min_along = if vertical { k.1.1 } else { k.1.0 };
                let along = min_along + if along_flag(k) & 2 != 0 && ratio > 0.0 { extra * k.4 / ratio } else { 0.0 };
                let (cs, cl) = place(if vertical { k.2 } else { k.3 }, 0.0, if vertical { w } else { h }, if vertical { k.1.0 } else { k.1.1 });
                let r = if vertical { Rect::new(cs, at, cl, along) } else { Rect::new(at, cs, along, cl) };
                self.container_rects.insert(key(k.0), r);
                at += along + sep;
            }
            return;
        }
        if class == "GridContainer" {
            let cols = (s.num("columns", 1.0) as usize).max(1);
            let mins: Vec<(f32, f32)> = kids.iter().map(|k| k.1).collect();
            let (mut cw, mut rh) = grid_sizes(&mins, cols);
            let hs = s.num("theme_override_constants/h_separation", 4.0);
            let vs = s.num("theme_override_constants/v_separation", 4.0);
            // Columns (rows) with an expanding child share what's left.
            let grow = |sizes: &mut Vec<f32>, space: f32, sep: f32, expands: Vec<bool>| {
                let left = space - sizes.iter().sum::<f32>() - sep * (sizes.len() as f32 - 1.0).max(0.0);
                let n = expands.iter().filter(|e| **e).count();
                if left > 0.0 && n > 0 {
                    for (s, e) in sizes.iter_mut().zip(expands) {
                        if e {
                            *s += left / n as f32;
                        }
                    }
                }
            };
            let col_expand = (0..cw.len()).map(|c| kids.iter().enumerate().any(|(i, k)| i % cols == c && k.2 & 2 != 0)).collect();
            let row_expand = (0..rh.len()).map(|r| kids.iter().enumerate().any(|(i, k)| i / cols == r && k.3 & 2 != 0)).collect();
            grow(&mut cw, w, hs, col_expand);
            grow(&mut rh, h, vs, row_expand);
            for (i, k) in kids.iter().enumerate() {
                let (c, r) = (i % cols, i / cols);
                let x = cw[..c].iter().sum::<f32>() + hs * c as f32;
                let y = rh[..r].iter().sum::<f32>() + vs * r as f32;
                let (px, pw) = place(k.2, x, cw[c], k.1.0);
                let (py, ph) = place(k.3, y, rh[r], k.1.1);
                self.container_rects.insert(key(k.0), Rect::new(px, py, pw, ph));
            }
            return;
        }
        let (ml, mt, mr, mb) = margins(s, class);
        let (cx, cy, cw, ch) = (ml, mt, (w - ml - mr).max(0.0), (h - mt - mb).max(0.0));
        let tabs = class == "TabContainer";
        let current = s.num("current_tab", 0.0).max(0.0) as usize;
        let split = match class {
            "HSplitContainer" => Some(false),
            "VSplitContainer" => Some(true),
            _ => None,
        };
        let n = kids.len().max(1) as f32;
        for (i, k) in kids.iter().enumerate() {
            let r = if class == "CenterContainer" {
                Rect::new(cx + (cw - k.1.0) / 2.0, cy + (ch - k.1.1) / 2.0, k.1.0, k.1.1)
            } else if tabs {
                // Only the current tab shows, under the tab bar.
                if i != current.min(kids.len() - 1) {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                } else {
                    Rect::new(cx, cy + 31.0, cw, (ch - 31.0).max(0.0))
                }
            } else if let Some(vertical) = split {
                // shortcut: split containers are shown halved (split_offset isn't applied); fine for a preview.
                if vertical { Rect::new(cx, cy + ch / n * i as f32, cw, ch / n) } else { Rect::new(cx + cw / n * i as f32, cy, cw / n, ch) }
            } else {
                let (px, pw) = place(k.2, cx, cw, k.1.0);
                let (py, ph) = place(k.3, cy, ch, k.1.1);
                Rect::new(px, py, pw, ph)
            };
            self.container_rects.insert(key(k.0), r);
        }
    }

    fn texture_file(&self, s: &Src, key: &str) -> Option<PathBuf> {
        res_to_path(self.ctx.project?, &s.ext_path(key)?)
    }

    fn draw2d(&mut self, s: &Src, class: &str, g: &Affine, d: &mut Drawn) {
        let poly = |pts: &[(f32, f32)]| pts.iter().map(|p| g.apply(*p)).collect::<Vec<_>>();
        const COLLISION_FILL: u32 = 0x00a0c84d;
        const COLLISION_LINE: u32 = 0x00a0c8ff;
        match class {
            "Sprite2D" => {
                let Some(file) = self.texture_file(s, "texture") else {
                    d.marker = Some(g.apply((0.0, 0.0)));
                    return;
                };
                let (mut w, mut h) = (self.ctx.image_size)(&file).unwrap_or((64.0, 64.0));
                if s.bool("region_enabled", false)
                    && let Some(n) = s.get("region_rect").and_then(|(v, _)| v.nums()).filter(|n| n.len() == 4)
                {
                    (w, h) = (n[2] as f32, n[3] as f32);
                }
                w /= s.num("hframes", 1.0).max(1.0);
                h /= s.num("vframes", 1.0).max(1.0);
                let (ox, oy) = s.vec2("offset", (0.0, 0.0));
                let (x, y) = if s.bool("centered", true) { (ox - w / 2.0, oy - h / 2.0) } else { (ox, oy) };
                let corners = poly(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)]);
                let whole = s.num("hframes", 1.0) <= 1.0 && s.num("vframes", 1.0) <= 1.0 && !s.bool("region_enabled", false);
                if g.axis_aligned() && whole {
                    let (x0, y0) = corners[0];
                    let (x1, y1) = corners[2];
                    d.image = Some((file, Rect::new(x0, y0, x1 - x0, y1 - y0)));
                } else {
                    d.shapes.push(Shape { rings: vec![corners], closed: true, fill: Some(0xffffff22), stroke: Some(0xffffff88) });
                }
            }
            "CollisionShape2D" => {
                let Some((shape, _)) = s.sub("shape") else {
                    d.marker = Some(g.apply((0.0, 0.0)));
                    return;
                };
                let ty = shape.attr("type").unwrap_or_default();
                let ring = match ty.as_str() {
                    "RectangleShape2D" => {
                        let (w, h) = sec_vec2(shape, "size", (20.0, 20.0));
                        vec![(-w / 2.0, -h / 2.0), (w / 2.0, -h / 2.0), (w / 2.0, h / 2.0), (-w / 2.0, h / 2.0)]
                    }
                    "CircleShape2D" => circle(0.0, 0.0, sec_num(shape, "radius", 10.0), 32),
                    "CapsuleShape2D" => {
                        let r = sec_num(shape, "radius", 10.0);
                        let hh = (sec_num(shape, "height", 30.0) / 2.0 - r).max(0.0);
                        let mut pts: Vec<(f32, f32)> = circle(0.0, -hh, r, 32).into_iter().filter(|p| p.1 <= -hh).collect();
                        pts.extend(circle(0.0, hh, r, 32).into_iter().filter(|p| p.1 >= hh));
                        hull(pts)
                    }
                    "SegmentShape2D" => {
                        let a = sec_vec2(shape, "a", (0.0, 0.0));
                        let b = sec_vec2(shape, "b", (0.0, 10.0));
                        d.shapes.push(Shape { rings: vec![poly(&[a, b])], closed: false, fill: None, stroke: Some(COLLISION_LINE) });
                        return;
                    }
                    "ConvexPolygonShape2D" | "ConcavePolygonShape2D" => sec_points(shape.value(if ty.starts_with("Convex") { "points" } else { "segments" })),
                    _ => {
                        d.marker = Some(g.apply((0.0, 0.0)));
                        return;
                    }
                };
                d.shapes.push(Shape { rings: vec![poly(&ring)], closed: true, fill: Some(COLLISION_FILL), stroke: Some(COLLISION_LINE) });
            }
            "CollisionPolygon2D" | "Polygon2D" | "LightOccluder2D" => {
                let pts = sec_points(s.get("polygon").map(|(v, _)| v));
                if pts.len() < 2 {
                    d.marker = Some(g.apply((0.0, 0.0)));
                    return;
                }
                let fill = if class == "Polygon2D" { s.get("color").and_then(|(v, _)| super::color_rgba(&v)).unwrap_or(0xffffffff) } else { COLLISION_FILL };
                d.shapes.push(Shape { rings: vec![poly(&pts)], closed: true, fill: Some(fill), stroke: (class != "Polygon2D").then_some(COLLISION_LINE) });
            }
            "Line2D" => {
                let pts = sec_points(s.get("points").map(|(v, _)| v));
                if pts.len() < 2 {
                    d.marker = Some(g.apply((0.0, 0.0)));
                    return;
                }
                let color = s.get("default_color").and_then(|(v, _)| super::color_rgba(&v)).unwrap_or(0xffffffff);
                d.shapes.push(Shape { rings: vec![poly(&pts)], closed: s.bool("closed", false), fill: None, stroke: Some(color) });
            }
            "Camera2D" => {
                let (zx, zy) = s.vec2("zoom", (1.0, 1.0));
                let (w, h) = (self.ctx.viewport.0 / zx.max(0.01), self.ctx.viewport.1 / zy.max(0.01));
                let (ox, oy) = s.vec2("offset", (0.0, 0.0));
                let (x, y) = if s.num("anchor_mode", 1.0) as i32 == 1 { (ox - w / 2.0, oy - h / 2.0) } else { (ox, oy) };
                // A camera follows its position but not its rotation (unless ignore_rotation is off; rare).
                let at = g.apply((0.0, 0.0));
                let r = vec![(at.0 + x, at.1 + y), (at.0 + x + w, at.1 + y), (at.0 + x + w, at.1 + y + h), (at.0 + x, at.1 + y + h)];
                d.shapes.push(Shape { rings: vec![r], closed: true, fill: None, stroke: Some(0xd070ffcc) });
                d.marker = Some(at);
            }
            "TileMapLayer" => self.draw_tiles(s, g, d),
            "RayCast2D" => {
                let t = s.vec2("target_position", (0.0, 50.0));
                d.shapes.push(Shape { rings: vec![poly(&[(0.0, 0.0), t])], closed: false, fill: None, stroke: Some(0xff6060ff) });
                d.marker = Some(g.apply((0.0, 0.0)));
            }
            _ => d.marker = Some(g.apply((0.0, 0.0))),
        }
    }

    /// A TileMapLayer's cells as squares of its tile size, colored by their atlas source.
    fn draw_tiles(&mut self, s: &Src, g: &Affine, d: &mut Drawn) {
        let Some((v, _)) = s.get("tile_map_data") else {
            d.marker = Some(g.apply((0.0, 0.0)));
            return;
        };
        let bytes = super::packed_bytes(&v).unwrap_or_default();
        let (tw, th) = match s.sub("tile_set") {
            Some((ts, _)) => sec_vec2(ts, "tile_size", (16.0, 16.0)),
            None => s
                .ext_path("tile_set")
                .and_then(|p| (self.ctx.read)(&p))
                .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("tile_size = ").and_then(|v| Value::parse(v)?.nums())))
                .filter(|n| n.len() >= 2)
                .map_or((16.0, 16.0), |n| (n[0] as f32, n[1] as f32)),
        };
        // Format 0: 2 bytes of version, then 12 per cell: x, y, source, atlas x, atlas y, alternative (i16 LE).
        let cells = bytes.get(2..).unwrap_or_default();
        let mut by_source: HashMap<i16, Vec<Vec<(f32, f32)>>> = HashMap::new();
        for c in cells.as_chunks::<12>().0 {
            let i = |o: usize| i16::from_le_bytes([c[o], c[o + 1]]);
            let (x, y, src) = (i(0) as f32 * tw, i(2) as f32 * th, i(4));
            if src < 0 {
                continue;
            }
            by_source.entry(src).or_default().push([(x, y), (x + tw, y), (x + tw, y + th), (x, y + th)].iter().map(|p| g.apply(*p)).collect());
        }
        if by_source.is_empty() {
            d.marker = Some(g.apply((0.0, 0.0)));
        }
        let palette = [0x6a9955cc, 0x4f8fbfcc, 0xc08a4acc, 0x9a6fc0cc, 0xb05a5acc, 0x4ab0a0cc];
        let mut sources: Vec<_> = by_source.into_iter().collect();
        sources.sort_by_key(|(k, _)| *k);
        for (src, rings) in sources {
            d.shapes.push(Shape { rings, closed: true, fill: Some(palette[src.unsigned_abs() as usize % palette.len()]), stroke: Some(0x00000033) });
        }
    }

    fn draw_control(&mut self, s: &Src, class: &str, g: &Affine, w: f32, h: f32, d: &mut Drawn) {
        let rect = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|p| g.apply(p)).to_vec();
        let screen = Rect::of_points(rect.iter().copied()).unwrap_or_default();
        let fs = font_size(s);
        let font_color = s.get("theme_override_colors/font_color").and_then(|(v, _)| super::color_rgba(&v));
        let text = |t: String, color: u32, align: u8, valign: u8, inset: f32| Text { text: t, rect: Rect::new(screen.x + inset, screen.y, (screen.w - inset * 2.0).max(0.0), screen.h), size: fs, color, align, valign };
        let mut fill = None;
        let mut stroke = Some(0x8c8c8c55);
        if inherits(class, "Label") {
            let t = s.text("text").unwrap_or_default();
            let t = if s.bool("uppercase", false) { t.to_uppercase() } else { t };
            d.text = Some(text(t, font_color.unwrap_or(0xffffffff), s.num("horizontal_alignment", 0.0) as u8, s.num("vertical_alignment", 0.0) as u8, 0.0));
        } else if inherits(class, "BaseButton") && !inherits(class, "TextureButton") {
            let flat = s.bool("flat", false) || inherits(class, "LinkButton") || inherits(class, "CheckBox") || inherits(class, "CheckButton");
            if !flat {
                fill = Some(0x2a2f3add);
                stroke = Some(0x3b4252ff);
            }
            let mut t = s.text("text").unwrap_or_default();
            if inherits(class, "CheckBox") {
                t = format!("☐ {t}");
            }
            let align = if inherits(class, "CheckBox") || inherits(class, "CheckButton") { 0 } else { s.num("alignment", 1.0) as u8 };
            d.text = Some(text(t, font_color.unwrap_or(0xdcdcdcff), align, 1, 4.0));
        } else if class == "ColorRect" {
            fill = Some(s.get("color").and_then(|(v, _)| super::color_rgba(&v)).unwrap_or(0xffffffff));
            stroke = None;
        } else if class == "Panel" || class == "PanelContainer" || class == "TabContainer" {
            fill = Some(0x1d2129dd);
        } else if class == "LineEdit" || class == "TextEdit" || class == "SpinBox" {
            fill = Some(0x161a20ff);
            stroke = Some(0x3b4252ff);
            let (t, c) = match s.text("text").filter(|t| !t.is_empty()) {
                Some(t) => (t, font_color.unwrap_or(0xdcdcdcff)),
                None => (s.text("placeholder_text").unwrap_or_default(), 0xdcdcdc66),
            };
            d.text = Some(text(t, c, 0, if class == "TextEdit" { 0 } else { 1 }, 6.0));
        } else if class == "ProgressBar" {
            fill = Some(0x161a20ff);
            let (min, max, v) = (s.num("min_value", 0.0), s.num("max_value", 100.0), s.num("value", 0.0));
            let f = if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
            let bar = [(0.0, 0.0), (w * f, 0.0), (w * f, h), (0.0, h)].map(|p| g.apply(p)).to_vec();
            d.shapes.push(Shape { rings: vec![rect.clone()], closed: true, fill, stroke });
            d.shapes.push(Shape { rings: vec![bar], closed: true, fill: Some(0x4f8fbfff), stroke: None });
            if s.bool("show_percentage", true) {
                d.text = Some(text(format!("{}%", (f * 100.0).round()), 0xdcdcdcff, 1, 1, 0.0));
            }
            return;
        } else if matches!(class, "TextureRect" | "TextureButton" | "NinePatchRect") {
            let key = if class == "TextureButton" { "texture_normal" } else { "texture" };
            if let Some(file) = self.texture_file(s, key) {
                d.image = Some((file, screen));
                stroke = None;
            }
        } else if class == "HSeparator" || class == "VSeparator" {
            let line = if class == "HSeparator" { vec![g.apply((0.0, h / 2.0)), g.apply((w, h / 2.0))] } else { vec![g.apply((w / 2.0, 0.0)), g.apply((w / 2.0, h))] };
            d.shapes.push(Shape { rings: vec![line], closed: false, fill: None, stroke: Some(0x8c8c8caa) });
            return;
        }
        d.shapes.push(Shape { rings: vec![rect], closed: true, fill: Some(fill.unwrap_or(0x00000001)), stroke });
    }

    fn draw3d(&mut self, s: &Src, class: &str, g: &M34, view: View3, d: &mut Drawn) {
        const COLLISION: (u32, u32) = (0x00a0c833, 0x00a0c8ff);
        let (pts, colors): (Vec<[f32; 3]>, (u32, u32)) = match class {
            "MeshInstance3D" => match s.sub("mesh") {
                Some((mesh, scene)) => {
                    let pts = mesh_points(mesh);
                    let color = material_color(s.sub("material_override").map(|(m, _)| m).or_else(|| mesh.value("material").and_then(|v| v.resource().filter(|r| !r.0).and_then(|r| scene.sub_resource(r.1)))));
                    (pts, color)
                }
                None => (Vec::new(), (0, 0)),
            },
            "CSGBox3D" => {
                let sz = s.vec3("size", [1.0; 3]);
                (box3(sz[0], sz[1], sz[2]), material_color(s.sub("material").map(|(m, _)| m)))
            }
            "CSGSphere3D" => (sphere_points(s.num("radius", 0.5)), material_color(s.sub("material").map(|(m, _)| m))),
            "CSGCylinder3D" => {
                let (r, h) = (s.num("radius", 0.5), s.num("height", 2.0));
                (ring3(-h / 2.0, r).into_iter().chain(ring3(h / 2.0, r)).collect(), material_color(s.sub("material").map(|(m, _)| m)))
            }
            "CollisionShape3D" => match s.sub("shape") {
                Some((shape, _)) => (shape_points(shape), COLLISION),
                None => (Vec::new(), (0, 0)),
            },
            _ => (Vec::new(), (0, 0)),
        };
        let at = project(view, g.o);
        d.depth = at.2;
        if pts.is_empty() {
            d.marker = Some((at.0, at.1));
            return;
        }
        let flat: Vec<(f32, f32)> = pts.iter().map(|p| {
            let q = project(view, g.apply(*p));
            (q.0, q.1)
        }).collect();
        // Sort by the top of the shape (its highest point toward the viewer).
        d.depth = pts.iter().map(|p| project(view, g.apply(*p)).2).fold(f32::MIN, f32::max);
        d.shapes.push(Shape { rings: vec![hull(flat)], closed: true, fill: Some(colors.0), stroke: Some(colors.1) });
    }
}

impl Walker<'_, '_> {
    /// The node's solid geometry ([`Mode::Perspective`]), relative to the node it belongs to.
    fn solid3d(&mut self, s: &Src, class: &str, g: &M34, owner: usize) {
        let own = |k: &str| s.get(k).map(|(v, _)| v);
        let (mesh, color, wire) = match class {
            "MeshInstance3D" => {
                let Some((mesh, scene)) = s.sub("mesh") else { return };
                let kind = mesh.attr("type").unwrap_or_default();
                let material = s
                    .sub("material_override")
                    .or_else(|| s.sub("surface_material_override/0"))
                    .map(|(m, _)| m)
                    .or_else(|| mesh.value("material").and_then(|v| v.resource().filter(|r| !r.0).and_then(|r| scene.sub_resource(r.1))));
                (solid(&kind, &|k| mesh.value(k)), material.and_then(albedo).unwrap_or(SOLID_DEFAULT), false)
            }
            "CSGBox3D" | "CSGSphere3D" | "CSGCylinder3D" | "CSGTorus3D" => (solid(class, &own), s.sub("material").and_then(|(m, _)| albedo(m)).unwrap_or(SOLID_DEFAULT), false),
            "CollisionShape3D" => {
                let Some((shape, _)) = s.sub("shape") else { return };
                (solid(&shape.attr("type").unwrap_or_default(), &|k| shape.value(k)), 0x00b4e0ff, true)
            }
            _ => return,
        };
        let Some((verts, indices)) = mesh else { return };
        let to_owner = self.out.globals.get(&owner).copied().unwrap_or(M34::IDENTITY);
        let verts = verts.into_iter().map(|v| to_owner.unapply(g.apply(v))).collect();
        self.out.parts.push(Part { node: owner, color, verts, indices, wire });
    }
}

/// Godot's gray for a mesh without a material.
const SOLID_DEFAULT: u32 = 0xb8bec8ff;

/// A material's color: a StandardMaterial3D's albedo, or a ShaderMaterial's albedo / color parameter.
fn albedo(m: &Section) -> Option<u32> {
    ["albedo_color", "shader_parameter/albedo", "shader_parameter/albedo_color", "shader_parameter/color", "shader_parameter/base_color"]
        .iter()
        .find_map(|k| m.value(k).and_then(|v| super::color_rgba(&v)))
}

type Mesh3 = (Vec<[f32; 3]>, Vec<u32>);

/// A primitive's triangles as Godot builds it (its sizes from `get`, Godot's defaults otherwise): primitive
/// meshes, CSG shapes and collision shapes.
pub fn solid(kind: &str, get: &dyn Fn(&str) -> Option<Value>) -> Option<Mesh3> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let n = |k: &str, d: f32| get(k).and_then(|v| v.num()).map_or(d, |v| v as f32);
    let v = |k: &str, d: &[f32]| get(k).and_then(|v| v.nums()).filter(|n| n.len() >= d.len()).map_or(d.to_vec(), |n| n.iter().map(|x| *x as f32).collect());
    let sphere = |r: f32, h: f32| {
        let p: Vec<(f32, f32)> = (0..=12).map(|i| (i as f32 / 12.0 * PI).sin_cos()).map(|(s, c)| (r * s, -h / 2.0 * c)).collect();
        lathe(&p, 24, false)
    };
    let cylinder = |rb: f32, rt: f32, h: f32| lathe(&[(0.0, -h / 2.0), (rb, -h / 2.0), (rt, h / 2.0), (0.0, h / 2.0)], 24, false);
    let capsule = |r: f32, h: f32| {
        let half = (h / 2.0 - r).max(0.0);
        let quarter = |i: i32| (i as f32 / 6.0 * FRAC_PI_2).sin_cos();
        let mut p: Vec<(f32, f32)> = (0..=6).map(quarter).map(|(s, c)| (r * s, -half - r * c)).collect();
        p.extend((0..=6).map(quarter).map(|(s, c)| (r * c, half + r * s)));
        lathe(&p, 24, false)
    };
    let torus = |inner: f32, outer: f32| {
        let (c, rr) = ((inner + outer) / 2.0, (outer - inner).abs() / 2.0);
        let p: Vec<(f32, f32)> = (0..12).map(|i| (i as f32 / 12.0 * TAU).sin_cos()).map(|(s, co)| (c + rr * co, rr * s)).collect();
        lathe(&p, 24, true)
    };
    Some(match kind {
        "BoxMesh" | "CSGBox3D" | "BoxShape3D" => {
            let s = v("size", &[1.0, 1.0, 1.0]);
            cuboid(s[0], s[1], s[2])
        }
        "PlaneMesh" => {
            let s = v("size", &[2.0, 2.0]);
            let (x, y) = (s[0] / 2.0, s[1] / 2.0);
            let verts = match n("orientation", 1.0) as i32 {
                0 => vec![[0.0, -y, -x], [0.0, -y, x], [0.0, y, x], [0.0, y, -x]],
                2 => vec![[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]],
                _ => vec![[-x, 0.0, -y], [x, 0.0, -y], [x, 0.0, y], [-x, 0.0, y]],
            };
            (verts, vec![0, 1, 2, 0, 2, 3])
        }
        "QuadMesh" => {
            let s = v("size", &[1.0, 1.0]);
            let (x, y) = (s[0] / 2.0, s[1] / 2.0);
            (vec![[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]], vec![0, 1, 2, 0, 2, 3])
        }
        "SphereMesh" => sphere(n("radius", 0.5), n("height", 1.0)),
        "CSGSphere3D" | "SphereShape3D" => {
            let r = n("radius", 0.5);
            sphere(r, 2.0 * r)
        }
        "CylinderMesh" => cylinder(n("bottom_radius", 0.5), n("top_radius", 0.5), n("height", 2.0)),
        "CSGCylinder3D" => {
            let r = n("radius", 0.5);
            let cone = matches!(get("cone"), Some(Value::Bool(true)));
            cylinder(r, if cone { 0.0 } else { r }, n("height", 2.0))
        }
        "CylinderShape3D" => {
            let r = n("radius", 0.5);
            cylinder(r, r, n("height", 2.0))
        }
        "CapsuleMesh" | "CapsuleShape3D" => capsule(n("radius", 0.5), n("height", 2.0)),
        "TorusMesh" | "CSGTorus3D" => torus(n("inner_radius", 0.5), n("outer_radius", 1.0)),
        "PrismMesh" => {
            let s = v("size", &[1.0, 1.0, 1.0]);
            let (x, y, z) = (s[0] / 2.0, s[1] / 2.0, s[2] / 2.0);
            let apex = -x + n("left_to_right", 0.5) * s[0];
            let verts = vec![[-x, -y, z], [x, -y, z], [apex, y, z], [-x, -y, -z], [x, -y, -z], [apex, y, -z]];
            (verts, vec![0, 1, 2, 5, 4, 3, 0, 3, 4, 0, 4, 1, 1, 4, 5, 1, 5, 2, 2, 5, 3, 2, 3, 0])
        }
        _ => return None,
    })
}

fn cuboid(sx: f32, sy: f32, sz: f32) -> Mesh3 {
    let (x, y, z) = (sx / 2.0, sy / 2.0, sz / 2.0);
    let verts = vec![[-x, -y, -z], [x, -y, -z], [x, y, -z], [-x, y, -z], [-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]];
    let faces = [[0, 1, 2, 3], [5, 4, 7, 6], [4, 0, 3, 7], [1, 5, 6, 2], [3, 2, 6, 7], [4, 5, 1, 0]];
    (verts, faces.iter().flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]]).collect())
}

/// A profile of (radius, height) points turned around the Y axis in `seg` steps; `closed`: the last point joins
/// the first.
fn lathe(profile: &[(f32, f32)], seg: usize, closed: bool) -> Mesh3 {
    let mut verts = Vec::with_capacity(profile.len() * seg);
    for &(r, y) in profile {
        for i in 0..seg {
            let (s, c) = (i as f32 / seg as f32 * std::f32::consts::TAU).sin_cos();
            verts.push([r * c, y, r * s]);
        }
    }
    let rows = if closed { profile.len() } else { profile.len().saturating_sub(1) };
    let mut indices = Vec::with_capacity(rows * seg * 6);
    for j in 0..rows {
        let (a, b) = (j * seg, (j + 1) % profile.len() * seg);
        for i in 0..seg {
            let k = (i + 1) % seg;
            indices.extend([a + i, b + i, b + k, a + i, b + k, a + k].map(|x| x as u32));
        }
    }
    (verts, indices)
}

/// A node's global transform (3D nodes of the scene file).
pub fn global3(lay: &SceneLayout, node: usize) -> Option<M34> {
    lay.globals.get(&node).copied()
}

/// The property change that moves a 3D node by `delta` (world meters); `snap`: round its position to steps of
/// this many meters.
pub fn move3d_changes(scene: &Scene, lay: &SceneLayout, node: usize, delta: [f32; 3], snap: Option<f32>) -> Vec<(String, Option<String>)> {
    let Some(Frame::Three(parent)) = lay.frames.get(&node).copied() else { return Vec::new() };
    let step = snap.filter(|s| *s > 0.0).map(|s| (s * UNITS_PER_METER) as f64);
    let snap_to = |v: f64| step.map_or(v, |s| (v / s).round() * s);
    vec![move_3d(scene, node, parent.unapply_vector(delta), &snap_to)]
}

/// A world point in a parent node's own coordinates (for placing a new child there in the 3D view).
pub fn local_point3(lay: &SceneLayout, scene: &Scene, parent: usize, world: [f32; 3]) -> Option<Vec<(String, String)>> {
    let p = match lay.globals.get(&parent) {
        Some(g) => *g,
        None if family(scene.nodes[parent].ty.as_deref().unwrap_or("Node")) == Family::Node => M34::IDENTITY,
        None => return None,
    };
    let l = p.unapply(world);
    Some(vec![("position".into(), fmt_vec3(l[0] as f64, l[1] as f64, l[2] as f64))])
}

fn sphere_points(r: f32) -> Vec<[f32; 3]> {
    let mut v = ring3(0.0, r);
    v.extend((0..16).map(|i| {
        let a = i as f32 / 16.0 * std::f32::consts::TAU;
        [r * a.cos(), r * a.sin(), 0.0]
    }));
    v.extend((0..16).map(|i| {
        let a = i as f32 / 16.0 * std::f32::consts::TAU;
        [0.0, r * a.sin(), r * a.cos()]
    }));
    v
}

fn capsule_points(r: f32, h: f32) -> Vec<[f32; 3]> {
    let half = (h / 2.0 - r).max(0.0);
    sphere_points(r).into_iter().map(|p| [p[0], p[1] + if p[1] >= 0.0 { half } else { -half }, p[2]]).collect()
}

fn mesh_points(mesh: &Section) -> Vec<[f32; 3]> {
    match mesh.attr("type").unwrap_or_default().as_str() {
        "BoxMesh" => {
            let s = sec_vec3(mesh, "size", [1.0; 3]);
            box3(s[0], s[1], s[2])
        }
        "PlaneMesh" => {
            let (w, d) = sec_vec2(mesh, "size", (2.0, 2.0));
            box3(w, 0.0, d)
        }
        "QuadMesh" => {
            let (w, h) = sec_vec2(mesh, "size", (1.0, 1.0));
            box3(w, h, 0.0)
        }
        "SphereMesh" => {
            let r = sec_num(mesh, "radius", 0.5);
            let h = sec_num(mesh, "height", 1.0);
            sphere_points(r).into_iter().map(|p| [p[0], p[1] * h / (2.0 * r).max(1e-4), p[2]]).collect()
        }
        "CylinderMesh" => {
            let h = sec_num(mesh, "height", 2.0);
            ring3(-h / 2.0, sec_num(mesh, "bottom_radius", 0.5)).into_iter().chain(ring3(h / 2.0, sec_num(mesh, "top_radius", 0.5))).collect()
        }
        "CapsuleMesh" => capsule_points(sec_num(mesh, "radius", 0.5), sec_num(mesh, "height", 2.0)),
        "PrismMesh" => {
            let s = sec_vec3(mesh, "size", [1.0; 3]);
            box3(s[0], s[1], s[2])
        }
        "TorusMesh" => ring3(0.0, sec_num(mesh, "outer_radius", 1.0)),
        _ => Vec::new(),
    }
}

fn shape_points(shape: &Section) -> Vec<[f32; 3]> {
    match shape.attr("type").unwrap_or_default().as_str() {
        "BoxShape3D" => {
            let s = sec_vec3(shape, "size", [1.0; 3]);
            box3(s[0], s[1], s[2])
        }
        "SphereShape3D" => sphere_points(sec_num(shape, "radius", 0.5)),
        "CapsuleShape3D" => capsule_points(sec_num(shape, "radius", 0.5), sec_num(shape, "height", 2.0)),
        "CylinderShape3D" => {
            let (r, h) = (sec_num(shape, "radius", 0.5), sec_num(shape, "height", 2.0));
            ring3(-h / 2.0, r).into_iter().chain(ring3(h / 2.0, r)).collect()
        }
        _ => Vec::new(),
    }
}

/// A material's albedo as fill and outline colors (Godot's default gray when there's none).
fn material_color(material: Option<&Section>) -> (u32, u32) {
    let c = material.and_then(|m| m.value("albedo_color")).and_then(|v| super::color_rgba(&v)).unwrap_or(0xa8b4c6ff);
    ((c & 0xffffff00) | 0xc0, (c & 0xffffff00) | 0xff)
}

// ───────────── turning drags into properties ─────────────

/// The property changes that move a node by (dx, dy) canvas units (`snap`: round its position to steps of
/// this many units). Empty when the node can't be moved that way (placed by a container, the root, not drawn).
pub fn move_changes(scene: &Scene, lay: &SceneLayout, node: usize, mode: Mode, dx: f32, dy: f32, snap: Option<f32>) -> Result<Vec<(String, Option<String>)>, String> {
    let Some(frame) = lay.frames.get(&node) else { return Ok(Vec::new()) };
    let snap_to = |v: f64| match snap {
        Some(s) if s > 0.0 => (v / s as f64).round() * s as f64,
        _ => v,
    };
    match (*frame, mode) {
        (Frame::Two(parent), Mode::TwoD) => {
            let (lx, ly) = parent.unapply_vector((dx, dy));
            Ok(vec![move_2d(scene, node, lx, ly, &snap_to)])
        }
        (Frame::Control { parent, in_container, .. }, Mode::TwoD) => {
            if in_container {
                return Err("Its container places it: change the container, or its size flags and minimum size.".into());
            }
            let (lx, ly) = parent.unapply_vector((dx, dy));
            let get = |k: &str| scene.value(node, k).and_then(|v| v.num()).unwrap_or(0.0);
            let nl = snap_to(get("offset_left") + lx as f64);
            let nt = snap_to(get("offset_top") + ly as f64);
            let (mx, my) = (nl - get("offset_left"), nt - get("offset_top"));
            Ok(vec![
                ("offset_left".into(), Some(fmt_float(nl))),
                ("offset_top".into(), Some(fmt_float(nt))),
                ("offset_right".into(), Some(fmt_float(get("offset_right") + mx))),
                ("offset_bottom".into(), Some(fmt_float(get("offset_bottom") + my))),
            ])
        }
        (Frame::Three(parent), Mode::ThreeD(view)) => {
            let local = parent.unapply_vector(unproject_vector(view, dx, dy));
            Ok(vec![move_3d(scene, node, local, &snap_to)])
        }
        _ => Ok(Vec::new()),
    }
}

fn move_2d(scene: &Scene, node: usize, lx: f32, ly: f32, snap: &dyn Fn(f64) -> f64) -> (String, Option<String>) {
    if let Some(n) = scene.value(node, "transform").and_then(|v| v.nums()).filter(|n| n.len() == 6) {
        let (x, y) = (snap(n[4] + lx as f64), snap(n[5] + ly as f64));
        return ("transform".into(), Some(format!("Transform2D({}, {}, {}, {}, {}, {})", fmt_num(n[0]), fmt_num(n[1]), fmt_num(n[2]), fmt_num(n[3]), fmt_num(x), fmt_num(y))));
    }
    let (x, y) = scene.value(node, "position").and_then(|v| v.nums()).filter(|n| n.len() >= 2).map_or((0.0, 0.0), |n| (n[0], n[1]));
    ("position".into(), Some(fmt_vec2(snap(x + lx as f64), snap(y + ly as f64))))
}

fn move_3d(scene: &Scene, node: usize, d: [f32; 3], snap: &dyn Fn(f64) -> f64) -> (String, Option<String>) {
    // In meters: the snap step is in canvas units.
    let snap_m = |v: f64| snap(v * UNITS_PER_METER as f64) / UNITS_PER_METER as f64;
    if let Some(n) = scene.value(node, "transform").and_then(|v| v.nums()).filter(|n| n.len() == 12) {
        let mut parts: Vec<String> = n[..9].iter().map(|v| fmt_num(*v)).collect();
        for i in 0..3 {
            let moved = d[i].abs() > 1e-6;
            parts.push(fmt_num(if moved { snap_m(n[9 + i] + d[i] as f64) } else { n[9 + i] }));
        }
        return ("transform".into(), Some(format!("Transform3D({})", parts.join(", "))));
    }
    let p = scene.value(node, "position").and_then(|v| v.nums()).filter(|n| n.len() >= 3).map_or([0.0; 3], |n| [n[0], n[1], n[2]]);
    let m = |i: usize| if d[i].abs() > 1e-6 { snap_m(p[i] + d[i] as f64) } else { p[i] };
    ("position".into(), Some(fmt_vec3(m(0), m(1), m(2))))
}

/// The offsets a Control gets when the side(s) `hx`, `hy` (-1, 0, 1) of its rect are dragged by (dx, dy).
pub fn resize_changes(scene: &Scene, lay: &SceneLayout, node: usize, hx: i8, hy: i8, dx: f32, dy: f32) -> Vec<(String, Option<String>)> {
    let Some(Frame::Control { parent, in_container: false, .. }) = lay.frames.get(&node).copied() else { return Vec::new() };
    let (lx, ly) = parent.unapply_vector((dx, dy));
    let get = |k: &str| scene.value(node, k).and_then(|v| v.num()).unwrap_or(0.0);
    let mut out = Vec::new();
    let mut add = |k: &str, d: f32| out.push((k.to_owned(), Some(fmt_float((get(k) + d as f64).round()))));
    match hx {
        -1 => add("offset_left", lx),
        1 => add("offset_right", lx),
        _ => {}
    }
    match hy {
        -1 => add("offset_top", ly),
        1 => add("offset_bottom", ly),
        _ => {}
    }
    out
}

/// A canvas point in a parent node's own coordinates (for placing a new child there).
pub fn local_point(lay: &SceneLayout, scene: &Scene, parent: usize, mode: Mode, x: f32, y: f32) -> Option<Vec<(String, String)>> {
    let fam = family(scene.nodes[parent].ty.as_deref().unwrap_or("Node"));
    // The parent's own transform: its frame (its parent's) and its local transform.
    let own = Src { scene, node: parent, over: None };
    match (mode, fam) {
        (Mode::TwoD, Family::Node2D) => {
            let p = match lay.frames.get(&parent) {
                Some(Frame::Two(p)) => p.then(&local2(&own)),
                _ => local2(&own),
            };
            let (lx, ly) = p.unapply((x, y));
            Some(vec![("position".into(), fmt_vec2(lx as f64, ly as f64))])
        }
        (Mode::TwoD, Family::Node | Family::Control) => {
            let base = match lay.frames.get(&parent) {
                Some(Frame::Control { parent: p, rect, .. }) => p.then(&Affine::translate(rect.x, rect.y)),
                _ => Affine::IDENTITY,
            };
            let (lx, ly) = base.unapply((x, y));
            Some(vec![("position".into(), fmt_vec2(lx as f64, ly as f64))])
        }
        (Mode::ThreeD(view), Family::Node3D | Family::Node) => {
            let p = match lay.frames.get(&parent) {
                Some(Frame::Three(p)) => p.then(&local3(&own)),
                _ if fam == Family::Node3D => local3(&own),
                _ => M34::IDENTITY,
            };
            let w = unproject_vector(view, x, y);
            let l = p.unapply(w);
            Some(vec![("position".into(), fmt_vec3(l[0] as f64, l[1] as f64, l[2] as f64))])
        }
        _ => None,
    }
}
