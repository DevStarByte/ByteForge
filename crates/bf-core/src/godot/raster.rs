//! The 3D view's renderer: triangles drawn in software with a depth buffer, flat shaded under a light from
//! above, on a sky with a ground grid; collision shapes as lines. Next to the picture it keeps which node each
//! pixel shows, so a click selects exactly what's under it. The rows are drawn by several threads at once.
//! Also reads what Godot's bake (the module's `godotBake`) wrote: the meshes a scene's scripts built.

use super::M34;

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn add_scaled(a: V3, b: V3, s: f32) -> V3 {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

/// An orbit camera: it looks at `target` from `dist` meters away, turned `yaw` around the vertical axis and
/// tilted `pitch` down (radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: V3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    /// The vertical field of view (radians).
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { target: [0.0; 3], yaw: 0.7, pitch: 0.6, dist: 20.0, fov: 60f32.to_radians() }
    }
}

impl Camera {
    /// Right, up and forward (where it looks), in world space.
    pub fn axes(&self) -> (V3, V3, V3) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let f = [-sy * cp, -sp, -cy * cp];
        let r = [cy, 0.0, -sy];
        (r, cross(r, f), f)
    }

    pub fn eye(&self) -> V3 {
        add_scaled(self.target, self.axes().2, -self.dist)
    }

    /// Pixels per unit at depth 1, for an image `h` pixels high.
    pub fn focal(&self, h: f32) -> f32 {
        h / 2.0 / (self.fov / 2.0).tan()
    }

    fn near(&self) -> f32 {
        (self.dist * 0.002).clamp(0.005, 0.5)
    }

    /// A world point on an image of `w`×`h` pixels: x, y and its distance in front of the camera (`None`:
    /// behind it).
    pub fn project(&self, p: V3, w: f32, h: f32) -> Option<(f32, f32, f32)> {
        let (r, u, f) = self.axes();
        let d = sub(p, self.eye());
        let z = dot(d, f);
        if z < self.near() {
            return None;
        }
        let k = self.focal(h) / z;
        Some((w / 2.0 + dot(d, r) * k, h / 2.0 - dot(d, u) * k, z))
    }

    /// The ray through pixel (x, y): its origin (the eye) and direction.
    pub fn ray(&self, x: f32, y: f32, w: f32, h: f32) -> (V3, V3) {
        let (r, u, f) = self.axes();
        let k = self.focal(h);
        let dir = norm(add_scaled(add_scaled(f, r, (x - w / 2.0) / k), u, (h / 2.0 - y) / k));
        (self.eye(), dir)
    }

    /// Where the ray through (x, y) meets the horizontal plane at `height`.
    pub fn ground(&self, x: f32, y: f32, w: f32, h: f32, height: f32) -> Option<V3> {
        let (o, d) = self.ray(x, y, w, h);
        if d[1].abs() < 1e-5 {
            return None;
        }
        let t = (height - o[1]) / d[1];
        (t > 0.0 && t < self.dist * 200.0).then(|| add_scaled(o, d, t))
    }
}

/// Something to draw: triangles (or lines) of a node, placed by `xf`.
pub struct Item<'a> {
    pub verts: &'a [V3],
    /// Three per triangle; empty: `verts` are the triangles.
    pub indices: &'a [u32],
    pub xf: M34,
    /// 0xRRGGBBAA.
    pub color: u32,
    /// What the pixels it covers report (a node + 1; 0 is nothing).
    pub id: u32,
    /// Its triangles' edges, as lines.
    pub wire: bool,
}

/// Colors, 0xRRGGBBAA.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub sky_top: u32,
    pub sky_bottom: u32,
    pub grid: u32,
    pub axis_x: u32,
    pub axis_z: u32,
    pub selection: u32,
}

pub struct Image {
    pub w: usize,
    pub h: usize,
    /// Blue, green, red, alpha per pixel (what GPUI's images hold).
    pub bgra: Vec<u8>,
    /// The id of what each pixel shows (0: nothing).
    pub ids: Vec<u32>,
}

impl Image {
    pub fn id_at(&self, x: usize, y: usize) -> u32 {
        if x < self.w && y < self.h { self.ids[y * self.w + x] } else { 0 }
    }
}

/// A triangle on the image: x, y, 1/z per corner.
struct Tri {
    p: [[f32; 3]; 3],
    color: [u8; 4],
    id: u32,
}

/// A line on the image (depth-tested, blended by its alpha).
struct Line {
    a: [f32; 3],
    b: [f32; 3],
    color: [u8; 4],
}

fn bgra(c: u32, shade: f32) -> [u8; 4] {
    let ch = |s: u32| ((((c >> s) & 0xff) as f32) * shade).clamp(0.0, 255.0) as u8;
    [ch(8), ch(16), ch(24), (c & 0xff) as u8]
}

fn mix(c: u32, o: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (a, b) = (((c >> s) & 0xff) as f32, ((o >> s) & 0xff) as f32);
        ((a + (b - a) * t) as u32) << s
    };
    ch(24) | ch(16) | ch(8) | (c & 0xff)
}

/// Draws the items seen by `cam` on a `w`×`h` image; `selected` (an id) is tinted and outlined.
pub fn render(items: &[Item], cam: &Camera, w: usize, h: usize, style: &Style, selected: u32) -> Image {
    let (wf, hf) = (w as f32, h as f32);
    let (r, u, f) = cam.axes();
    let eye = cam.eye();
    let near = cam.near();
    let k = cam.focal(hf);
    let light = norm([0.35, 0.85, 0.45]);
    let lv = [dot(light, r), dot(light, u), dot(light, f)];
    let to_view = |p: V3| {
        let d = sub(p, eye);
        [dot(d, r), dot(d, u), dot(d, f)]
    };
    let to_screen = |v: V3| [wf / 2.0 + v[0] * k / v[2], hf / 2.0 - v[1] * k / v[2], 1.0 / v[2]];
    let mut tris: Vec<Tri> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();
    let add_line = |a: V3, b: V3, color: [u8; 4], lines: &mut Vec<Line>| {
        if let Some((a, b)) = clip_segment(a, b, near) {
            lines.push(Line { a: to_screen(a), b: to_screen(b), color });
        }
    };
    let mut view: Vec<V3> = Vec::new();
    for it in items {
        view.clear();
        view.extend(it.verts.iter().map(|v| to_view(it.xf.apply(*v))));
        let count = if it.indices.is_empty() { view.len() } else { it.indices.len() } / 3 * 3;
        let at = |i: usize| if it.indices.is_empty() { i } else { it.indices[i] as usize };
        let line_color = bgra(it.color, 1.0);
        let base = if selected != 0 && it.id == selected { mix(it.color, style.selection, 0.3) } else { it.color };
        for t in (0..count).step_by(3) {
            let (ia, ib, ic) = (at(t), at(t + 1), at(t + 2));
            let (Some(&a), Some(&b), Some(&c)) = (view.get(ia), view.get(ib), view.get(ic)) else { continue };
            if it.wire {
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    add_line(p, q, line_color, &mut lines);
                }
                continue;
            }
            let n = cross(sub(b, a), sub(c, a));
            let len = dot(n, n).sqrt();
            if len < 1e-12 {
                continue;
            }
            // Both sides lit alike: meshes from any source, whatever their winding.
            let shade = 0.45 + 0.55 * (dot(n, lv) / len).abs();
            let color = bgra(base, shade);
            let poly = clip_near(&[a, b, c], near);
            for i in 1..poly.len().saturating_sub(1) {
                tris.push(Tri { p: [to_screen(poly[0]), to_screen(poly[i]), to_screen(poly[i + 1])], color, id: it.id });
            }
        }
    }
    // The ground grid around where the camera looks, lines every 1, 10, 100... meters.
    let step = 10f32.powf((cam.dist / 4.0).max(0.1).log10().floor());
    let (cx, cz) = ((cam.target[0] / step).round() * step, (cam.target[2] / step).round() * step);
    let reach = step * 40.0;
    for i in -40..=40 {
        let o = i as f32 * step;
        let (x, z) = (cx + o, cz + o);
        let major = |v: f32| ((v / step).round() as i64).rem_euclid(10) == 0;
        let strong = (style.grid & 0xffffff00) | ((style.grid & 0xff) * 5 / 2).min(0xff);
        let c = |axis: bool, axis_color: u32, v: f32| bgra(if axis { axis_color } else if major(v) { strong } else { style.grid }, 1.0);
        // A line along Z at x (the Z axis is blue in Godot), one along X at z (red).
        add_line(to_view([x, 0.0, cz - reach]), to_view([x, 0.0, cz + reach]), c(x.abs() < step * 0.01, style.axis_z, x), &mut lines);
        add_line(to_view([cx - reach, 0.0, z]), to_view([cx + reach, 0.0, z]), c(z.abs() < step * 0.01, style.axis_x, z), &mut lines);
    }

    let mut img = Image { w, h, bgra: vec![0; w * h * 4], ids: vec![0; w * h] };
    if w == 0 || h == 0 {
        return img;
    }
    let mut depth = vec![0f32; w * h];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let band = h.div_ceil(threads);
    let (tris, lines) = (&tris, &lines);
    std::thread::scope(|scope| {
        for (i, ((px, ids), dep)) in img.bgra.chunks_mut(band * w * 4).zip(img.ids.chunks_mut(band * w)).zip(depth.chunks_mut(band * w)).enumerate() {
            let y0 = i * band;
            scope.spawn(move || {
                let rows = ids.len() / w;
                let mut b = Band { w, y0, y1: y0 + rows, px, ids, depth: dep };
                b.sky(style, h);
                for t in tris {
                    b.tri(t);
                }
                for l in lines {
                    b.line(l);
                }
            });
        }
    });
    if selected != 0 {
        outline(&mut img, selected, bgra(style.selection, 1.0));
    }
    img
}

/// The part of a triangle (or any convex polygon) in front of the near plane.
fn clip_near(poly: &[V3], near: f32) -> Vec<V3> {
    let mut out = Vec::with_capacity(4);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ina, inb) = (a[2] >= near, b[2] >= near);
        if ina {
            out.push(a);
        }
        if ina != inb {
            let t = (near - a[2]) / (b[2] - a[2]);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, near]);
        }
    }
    out
}

fn clip_segment(a: V3, b: V3, near: f32) -> Option<(V3, V3)> {
    match (a[2] >= near, b[2] >= near) {
        (true, true) => Some((a, b)),
        (false, false) => None,
        (ina, _) => {
            let t = (near - a[2]) / (b[2] - a[2]);
            let m = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, near];
            Some(if ina { (a, m) } else { (m, b) })
        }
    }
}

/// Rows `y0..y1` of the image, drawn by one thread.
struct Band<'a> {
    w: usize,
    y0: usize,
    y1: usize,
    px: &'a mut [u8],
    ids: &'a mut [u32],
    depth: &'a mut [f32],
}

impl Band<'_> {
    fn sky(&mut self, style: &Style, h: usize) {
        for y in self.y0..self.y1 {
            let c = bgra(mix(style.sky_top, style.sky_bottom, y as f32 / h.max(1) as f32), 1.0);
            let row = (y - self.y0) * self.w * 4;
            for x in 0..self.w {
                self.px[row + x * 4..row + x * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }

    fn tri(&mut self, t: &Tri) {
        let [a, b, c] = t.p;
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-6 {
            return;
        }
        let miny = (a[1].min(b[1]).min(c[1]).floor().max(self.y0 as f32)) as usize;
        let maxy = a[1].max(b[1]).max(c[1]).ceil().min(self.y1 as f32 - 1.0);
        let minx = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let maxx = a[0].max(b[0]).max(c[0]).ceil().min(self.w as f32 - 1.0);
        if maxy < miny as f32 || maxx < minx as f32 || maxy < 0.0 || maxx < 0.0 {
            return;
        }
        let (maxy, maxx) = (maxy as usize, maxx as usize);
        let inv = 1.0 / area;
        // Edge functions, stepped along each row.
        let edge = |p: [f32; 3], q: [f32; 3], x: f32, y: f32| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
        for y in miny..=maxy {
            let fy = y as f32 + 0.5;
            let fx = minx as f32 + 0.5;
            let (mut w0, mut w1, mut w2) = (edge(b, c, fx, fy) * inv, edge(c, a, fx, fy) * inv, edge(a, b, fx, fy) * inv);
            let (d0, d1, d2) = (-(c[1] - b[1]) * inv, -(a[1] - c[1]) * inv, -(b[1] - a[1]) * inv);
            let row = (y - self.y0) * self.w;
            for x in minx..=maxx {
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let iz = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let i = row + x;
                    if iz > self.depth[i] {
                        self.depth[i] = iz;
                        self.ids[i] = t.id;
                        self.px[i * 4..i * 4 + 4].copy_from_slice(&[t.color[0], t.color[1], t.color[2], 255]);
                    }
                }
                w0 += d0;
                w1 += d1;
                w2 += d2;
            }
        }
    }

    fn line(&mut self, l: &Line) {
        // Only the part inside this band (a line can reach far off the picture).
        let (x0, y0, x1, y1) = (0.0, self.y0 as f32, self.w as f32 - 0.001, self.y1 as f32 - 0.001);
        let (dx, dy) = (l.b[0] - l.a[0], l.b[1] - l.a[1]);
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, q) in [(-dx, l.a[0] - x0), (dx, x1 - l.a[0]), (-dy, l.a[1] - y0), (dy, y1 - l.a[1])] {
            if p == 0.0 {
                if q < 0.0 {
                    return;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
            }
        }
        if t0 > t1 {
            return;
        }
        let at = |t: f32| [l.a[0] + dx * t, l.a[1] + dy * t, l.a[2] + (l.b[2] - l.a[2]) * t];
        let (a, b) = (at(t0), at(t1));
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as usize;
        let alpha = l.color[3] as f32 / 255.0;
        for s in 0..=steps {
            let t = if steps == 0 { 0.0 } else { s as f32 / steps as f32 };
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            if x < 0.0 || y < self.y0 as f32 || x >= self.w as f32 || y >= self.y1 as f32 {
                continue;
            }
            let i = (y as usize - self.y0) * self.w + x as usize;
            let iz = a[2] + (b[2] - a[2]) * t;
            // A little in front, so lines on a surface (the grid on the ground) show.
            if iz * 1.002 >= self.depth[i] {
                for (c, n) in self.px[i * 4..i * 4 + 3].iter_mut().zip(l.color) {
                    *c = (*c as f32 + (n as f32 - *c as f32) * alpha) as u8;
                }
            }
        }
    }
}

/// Outlines what shows `id`: its pixels next to others.
fn outline(img: &mut Image, id: u32, color: [u8; 4]) {
    let (w, h) = (img.w, img.h);
    let edge: Vec<usize> = (0..w * h)
        .filter(|&i| {
            img.ids[i] == id && {
                let (x, y) = (i % w, i / w);
                x == 0 || y == 0 || x + 1 == w || y + 1 == h || img.ids[i - 1] != id || img.ids[i + 1] != id || img.ids[i - w] != id || img.ids[i + w] != id
            }
        })
        .collect();
    for i in edge {
        img.bgra[i * 4..i * 4 + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
    }
}

/// A mesh Godot built for a scene: relative to the node of the scene file at `path` ("." is the root).
#[derive(Clone, Debug, PartialEq)]
pub struct Baked {
    pub path: String,
    /// 0xRRGGBBAA.
    pub color: u32,
    pub verts: Vec<V3>,
    pub indices: Vec<u32>,
}

/// Reads a bake: "BFGB", version 1, the part count, then per part its node path, color, vertices and indices
/// (little-endian, as the module's bake script writes them).
pub fn read_bake(bytes: &[u8]) -> Result<Vec<Baked>, String> {
    let bad = || "The bake file is cut short or not a bake.".to_owned();
    if bytes.get(0..4) != Some(b"BFGB".as_slice()) {
        return Err(bad());
    }
    let mut pos = 4usize;
    let read_u32 = |pos: &mut usize| -> Result<u32, String> {
        let b = bytes.get(*pos..*pos + 4).ok_or_else(bad)?;
        *pos += 4;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if read_u32(&mut pos)? != 1 {
        return Err("The bake was written by another version of the Godot module.".into());
    }
    let count = read_u32(&mut pos)? as usize;
    let mut out = Vec::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        let len = read_u32(&mut pos)? as usize;
        let path = String::from_utf8_lossy(bytes.get(pos..pos + len).ok_or_else(bad)?).into_owned();
        pos += len;
        let color = read_u32(&mut pos)?;
        let nv = read_u32(&mut pos)? as usize;
        let vb = bytes.get(pos..pos + nv * 12).ok_or_else(bad)?;
        pos += nv * 12;
        let f = |i: usize| f32::from_le_bytes([vb[i], vb[i + 1], vb[i + 2], vb[i + 3]]);
        let verts = (0..nv).map(|i| [f(i * 12), f(i * 12 + 4), f(i * 12 + 8)]).collect();
        let ni = read_u32(&mut pos)? as usize;
        let ib = bytes.get(pos..pos + ni * 4).ok_or_else(bad)?;
        pos += ni * 4;
        let indices = ib.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        out.push(Baked { path, color, verts, indices });
    }
    Ok(out)
}
