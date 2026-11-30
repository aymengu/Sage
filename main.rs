//! Blender 6.0 UI — gpui port. Every frame the UI is built into a display list
//! (shapes, labels, hit regions), then painted into canvases.

use gpui::{
    canvas, div, fill, hsla, point, prelude::*, px, rgb, size, App, Application, Bounds, Context,
    Corners, Edges, FocusHandle, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, Render, ScrollWheelEvent, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use std::collections::{BTreeMap, HashSet};
use std::f32::consts::{PI, TAU};
use std::time::Instant;

type V3 = [f32; 3];
type R4 = [f32; 4];

const NR: f32 = 0.05;
const D2R: f32 = PI / 180.0;
const TABS: [&str; 5] = ["Layout", "Modeling", "Sculpting", "Shading", "Rendering"];
const NAMES: [&str; 3] = ["Camera", "Cube", "Light"];
const CAMP: V3 = [7.36, -6.93, 4.96];
const LITP: V3 = [4.08, 1.0, 5.9];
const LV: V3 = [-0.3, 0.6, 0.74];
const BRUSHES: [&str; 11] = ["Draw", "Clay Strips", "Grab", "Smooth", "Mask", "Box Select", "Move", "Rotate", "Scale", "Transform", "Annotate"];
const BAB: [&str; 11] = ["Dr", "Cl", "Gr", "Sm", "Mk", "Bx", "Mv", "Ro", "Sc", "Tf", "An"];
const ENGINES: &[&str] = &["EEVEE", "CYCLES", "WORKBENCH"];
const DENOISERS: &[&str] = &["OpenImageDenoise", "OptiX", "None"];
const VTRANS: &[&str] = &["AgX", "Filmic", "Standard"];
const FORMATS: &[&str] = &["PNG", "JPEG", "OpenEXR"];
const FILTERS: &[&str] = &["Blackman-Harris", "Box", "Gaussian"];
const LOOKS: &[&str] = &["None", "High Contrast"];
const METHODS: &[&str] = &["Probe", "Screen-Trace"];

const CV0: [V3; 8] = [
    [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
    [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
];
const CF: [[usize; 4]; 6] = [[0, 1, 2, 3], [4, 5, 6, 7], [0, 1, 5, 4], [3, 2, 6, 7], [1, 2, 6, 5], [0, 3, 7, 4]];

// ───────────────────────── colours & small math ─────────────────────────
fn c(h: u32) -> Hsla {
    rgb(h).into()
}
fn ca(h: u32, a: f32) -> Hsla {
    let mut x: Hsla = rgb(h).into();
    x.a = a;
    x
}
fn q8(x: f32) -> u32 {
    x.clamp(0.0, 255.0) as u32
}
fn cf(r: f32, g: f32, b: f32) -> Hsla {
    rgb((q8(r) << 16) | (q8(g) << 8) | q8(b)).into()
}
fn none() -> Hsla {
    hsla(0.0, 0.0, 0.0, 0.0)
}
fn inr(r: R4, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn rotv(a: V3, r: V3) -> V3 {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = (r[0].cos(), r[0].sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    let (cs, sn) = (r[1].cos(), r[1].sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = (r[2].cos(), r[2].sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    [x, y, z]
}
fn rotinv(a: V3, r: V3) -> V3 {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = ((-r[2]).cos(), (-r[2]).sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    let (cs, sn) = ((-r[1]).cos(), (-r[1]).sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = ((-r[0]).cos(), (-r[0]).sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    [x, y, z]
}

struct Basis {
    ph: V3,
    f: V3,
    r: V3,
    u: V3,
}
fn basis(yaw: f32, pit: f32) -> Basis {
    let (a, b) = (yaw.cos(), yaw.sin());
    let (c2, d) = (pit.cos(), pit.sin());
    Basis { ph: [b * c2, -a * c2, d], f: [-b * c2, a * c2, -d], r: [a, b, 0.0], u: [-b * d, a * d, c2] }
}

// ───────────────────────── clipping (kills edge-on spikes) ─────────────────────────
fn clip_seg(r: R4, a: [f32; 2], b: [f32; 2]) -> Option<[f32; 4]> {
    if ![a[0], a[1], b[0], b[1]].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (pp, qq) in [(-dx, a[0] - r[0]), (dx, r[0] + r[2] - a[0]), (-dy, a[1] - r[1]), (dy, r[1] + r[3] - a[1])] {
        if pp == 0.0 {
            if qq < 0.0 {
                return None;
            }
        } else {
            let t = qq / pp;
            if pp < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    Some([a[0] + dx * t0, a[1] + dy * t0, a[0] + dx * t1, a[1] + dy * t1])
}

fn clip_poly(r: R4, pts: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut cur: Vec<[f32; 2]> = pts.to_vec();
    for side in 0..4 {
        if cur.is_empty() {
            break;
        }
        let inside = |p: [f32; 2]| match side {
            0 => p[0] >= r[0],
            1 => p[0] <= r[0] + r[2],
            2 => p[1] >= r[1],
            _ => p[1] <= r[1] + r[3],
        };
        let cut = |a: [f32; 2], b: [f32; 2]| -> [f32; 2] {
            match side {
                0 => {
                    let t = (r[0] - a[0]) / (b[0] - a[0]);
                    [r[0], a[1] + (b[1] - a[1]) * t]
                }
                1 => {
                    let x = r[0] + r[2];
                    let t = (x - a[0]) / (b[0] - a[0]);
                    [x, a[1] + (b[1] - a[1]) * t]
                }
                2 => {
                    let t = (r[1] - a[1]) / (b[1] - a[1]);
                    [a[0] + (b[0] - a[0]) * t, r[1]]
                }
                _ => {
                    let y = r[1] + r[3];
                    let t = (y - a[1]) / (b[1] - a[1]);
                    [a[0] + (b[0] - a[0]) * t, y]
                }
            }
        };
        let n = cur.len();
        let mut out = vec![];
        for i in 0..n {
            let (a, b) = (cur[i], cur[(i + 1) % n]);
            let (ia, ib) = (inside(a), inside(b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                out.push(cut(a, b));
            }
        }
        cur = out;
    }
    cur
}

// ───────────────────────── display list ─────────────────────────
enum Prim {
    Rect { r: R4, rad: f32, col: Hsla, bw: f32, bc: Hsla },
    Poly { p: Vec<[f32; 2]>, col: Hsla },
    Lines { s: Vec<[f32; 4]>, w: f32, col: Hsla },
}
struct Lbl {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    s: String,
    sz: f32,
    col: Hsla,
    al: u8,
}
#[derive(Default)]
struct Layer {
    prims: Vec<Prim>,
    lbls: Vec<Lbl>,
}

#[derive(Clone, Copy)]
enum Cmd {
    New, Save, Open, Quit, Undo, Redo, HideSel, HideUns, Deselect, UnhideAll, Restore, Render, Start, End, Play,
    Wire, Xray, Overlays, Gizmo, ResetView, Frame, Help, ModeObject, ModeEdit, ModeSculpt, Del, ClearLoc,
    ClearRot, ClearScl, Snap, SelObj(usize), AddObj(usize), SelNext,
}

#[derive(Clone, Copy)]
enum Act {
    Noop,
    CloseMenu,
    Menu(usize, f32, f32),
    Cmd(Cmd),
    Tab(usize),
    Sel(usize),
    Eye(usize),
    Tool(usize),
    Brush(usize),
    Shade(usize),
    Vtog(u8),
    VB(u8),
    PTab(usize),
    Sec(&'static str),
    Toggle(&'static str),
    Set(&'static str, usize),
    Slide(&'static str, f32, f32, u8, f32, f32),
    Dd(&'static str, &'static [&'static str], R4),
    Num(u8, u8),
    Scrub(f32, f32),
    Tr(u8),
    Key,
    ShelfTab(usize),
}

struct Dl {
    layers: Vec<Layer>,
    li: usize,
    hits: Vec<(R4, Act)>,
    clip: Option<R4>,
}
impl Dl {
    fn new() -> Self {
        Dl { layers: vec![Layer::default(), Layer::default()], li: 0, hits: vec![], clip: None }
    }
    fn cur(&mut self) -> &mut Layer {
        let i = self.li;
        &mut self.layers[i]
    }
    fn hit(&mut self, r: R4, a: Act) {
        self.hits.push((r, a));
    }
    fn rect(&mut self, r: R4, rad: f32, col: Hsla) {
        self.rect_b(r, rad, col, 0.0, none());
    }
    fn frame(&mut self, r: R4, rad: f32, w: f32, col: Hsla) {
        self.rect_b(r, rad, none(), w, col);
    }
    fn rect_b(&mut self, r: R4, rad: f32, col: Hsla, bw: f32, bc: Hsla) {
        let mut r = r;
        if let Some(cr) = self.clip {
            let (x0, y0) = (r[0].max(cr[0]), r[1].max(cr[1]));
            let (x1, y1) = ((r[0] + r[2]).min(cr[0] + cr[2]), (r[1] + r[3]).min(cr[1] + cr[3]));
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            r = [x0, y0, x1 - x0, y1 - y0];
        }
        if r[2] <= 0.0 || r[3] <= 0.0 {
            return;
        }
        self.cur().prims.push(Prim::Rect { r, rad, col, bw, bc });
    }
    fn lines(&mut self, segs: &[[f32; 4]], w: f32, col: Hsla) {
        let s: Vec<[f32; 4]> = segs
            .iter()
            .filter_map(|g| match self.clip {
                Some(cr) => clip_seg(cr, [g[0], g[1]], [g[2], g[3]]),
                None => Some(*g),
            })
            .filter(|g| g.iter().all(|v| v.is_finite()) && (g[2] - g[0]).hypot(g[3] - g[1]) > 0.05)
            .collect();
        if !s.is_empty() {
            self.cur().prims.push(Prim::Lines { s, w, col });
        }
    }
    fn line(&mut self, a: [f32; 2], b: [f32; 2], w: f32, col: Hsla) {
        self.lines(&[[a[0], a[1], b[0], b[1]]], w, col);
    }
    fn dashed(&mut self, a: [f32; 2], b: [f32; 2], w: f32, col: Hsla, dash: f32) {
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if !l.is_finite() || l < 0.1 || l > 5000.0 {
            return;
        }
        let n = (l / (dash * 2.0)).ceil() as i32;
        let mut segs = vec![];
        for i in 0..n {
            let t0 = i as f32 * dash * 2.0 / l;
            let t1 = ((i as f32 * 2.0 + 1.0) * dash / l).min(1.0);
            segs.push([a[0] + (b[0] - a[0]) * t0, a[1] + (b[1] - a[1]) * t0, a[0] + (b[0] - a[0]) * t1, a[1] + (b[1] - a[1]) * t1]);
        }
        self.lines(&segs, w, col);
    }
    fn poly(&mut self, p: &[[f32; 2]], col: Hsla) {
        if p.len() < 3 || p.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
            return;
        }
        let v = match self.clip {
            Some(cr) => clip_poly(cr, p),
            None => p.to_vec(),
        };
        if v.len() < 3 {
            return;
        }
        let mut a = 0.0_f32;
        for i in 0..v.len() {
            let (p0, p1) = (v[i], v[(i + 1) % v.len()]);
            a += p0[0] * p1[1] - p1[0] * p0[1];
        }
        if a.abs() * 0.5 < 0.4 {
            return;
        }
        self.cur().prims.push(Prim::Poly { p: v, col });
    }
    fn circle_pts(ctr: [f32; 2], r: f32) -> Vec<[f32; 2]> {
        let n = if r < 4.0 { 10 } else { 24 };
        (0..n).map(|i| {
            let a = i as f32 / n as f32 * TAU;
            [ctr[0] + a.cos() * r, ctr[1] + a.sin() * r]
        }).collect()
    }
    fn circle(&mut self, ctr: [f32; 2], r: f32, col: Hsla) {
        let p = Self::circle_pts(ctr, r);
        self.poly(&p, col);
    }
    fn ring(&mut self, ctr: [f32; 2], r: f32, w: f32, col: Hsla) {
        let p = Self::circle_pts(ctr, r);
        let segs: Vec<[f32; 4]> = (0..p.len()).map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            [a[0], a[1], b[0], b[1]]
        }).collect();
        self.lines(&segs, w, col);
    }
    fn text(&mut self, x: f32, cy: f32, s: &str, sz: f32, col: Hsla, al: u8) {
        if let Some(cr) = self.clip {
            if !inr(cr, [x, cy]) {
                return;
            }
        }
        let h = sz * 1.7;
        let bx = match al {
            0 => x,
            1 => x - 200.0,
            _ => x - 400.0,
        };
        self.cur().lbls.push(Lbl { x: bx, y: cy - h / 2.0, w: 400.0, h, s: s.to_string(), sz, col, al });
    }
    fn tri(&mut self, ctr: [f32; 2], s: f32, dir: f32, col: Hsla) {
        self.poly(&[[ctr[0] + dir * s, ctr[1]], [ctr[0] - dir * s * 0.7, ctr[1] - s], [ctr[0] - dir * s * 0.7, ctr[1] + s]], col);
    }
    fn chevron(&mut self, p: [f32; 2]) {
        self.lines(&[[p[0] - 2.5, p[1] - 1.5, p[0], p[1] + 1.0], [p[0], p[1] + 1.0, p[0] + 2.5, p[1] - 1.5]], 1.0, c(0xaaaaaa));
    }
}

fn paint_prims(prims: &[Prim], o: Point<Pixels>, window: &mut Window) {
    let pt = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
    for p in prims {
        match p {
            Prim::Rect { r, rad, col, bw, bc } => {
                let b = Bounds::new(pt(r[0], r[1]), size(px(r[2]), px(r[3])));
                let mut q = fill(b, *col);
                q.corner_radii = Corners::all(px(*rad));
                if *bw > 0.0 {
                    q.border_widths = Edges::all(px(*bw));
                    q.border_color = *bc;
                }
                window.paint_quad(q);
            }
            Prim::Poly { p, col } => {
                let mut pb = PathBuilder::fill();
                pb.move_to(pt(p[0][0], p[0][1]));
                for q in &p[1..] {
                    pb.line_to(pt(q[0], q[1]));
                }
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, *col);
                }
            }
            Prim::Lines { s, w, col } => {
                let mut pb = PathBuilder::stroke(px(*w));
                for g in s {
                    pb.move_to(pt(g[0], g[1]));
                    pb.line_to(pt(g[2], g[3]));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, *col);
                }
            }
        }
    }
}

fn lbl_div(l: Lbl) -> gpui::Div {
    let d = div()
        .absolute()
        .left(px(l.x))
        .top(px(l.y))
        .w(px(l.w))
        .h(px(l.h))
        .flex()
        .items_center()
        .text_size(px(l.sz))
        .text_color(l.col)
        .whitespace_nowrap();
    let d = match l.al {
        0 => d.justify_start(),
        1 => d.justify_center(),
        _ => d.justify_end(),
    };
    d.child(SharedString::from(l.s))
}

// ───────────────────────── view / projection ─────────────────────────
#[derive(Clone)]
struct View {
    yaw: f32,
    pit: f32,
    dist: f32,
    zoom: f32,
    t: V3,
    ortho: bool,
    cam: bool,
    shading: usize,
    xray: bool,
    overlays: bool,
    gizmo: bool,
}
impl View {
    fn new() -> Self {
        Self { yaw: 66.0 * D2R, pit: 27.0 * D2R, dist: 26.0, zoom: 1.0, t: [0.0; 3], ortho: false, cam: false, shading: 1, xray: false, overlays: true, gizmo: true }
    }
    fn name(&self) -> String {
        if self.cam {
            return "Camera Perspective".into();
        }
        let q = |a: f32| a.rem_euclid(TAU);
        let n = |a: f32, b: f32| (a - b).abs() < 1e-3 || (a - b).abs() > TAU - 1e-3;
        let (y, p) = (q(self.yaw), q(self.pit));
        let ax = if n(p, 0.0) {
            if n(y, 0.0) { "Front" } else if n(y, PI) { "Back" } else if n(y, PI / 2.0) { "Right" } else if n(y, 3.0 * PI / 2.0) { "Left" } else { "" }
        } else if n(y, 0.0) && n(p, PI / 2.0) {
            "Top"
        } else if n(y, 0.0) && n(p, 3.0 * PI / 2.0) {
            "Bottom"
        } else {
            ""
        };
        format!("{}{}", if ax.is_empty() { "User" } else { ax }, if self.ortho { " Orthographic" } else { " Perspective" })
    }
}

struct Proj {
    e: V3,
    b: Basis,
    fp: f32,
    cx: f32,
    cy: f32,
    ortho: bool,
    dist: f32,
}
impl Proj {
    fn q(&self, p: V3) -> V3 {
        let d = sub(p, self.e);
        [dot(d, self.b.r), dot(d, self.b.u), dot(d, self.b.f)]
    }
    fn s(&self, q: V3) -> [f32; 2] {
        if self.ortho {
            let k = self.fp / self.dist;
            [self.cx + q[0] * k, self.cy - q[1] * k]
        } else {
            [self.cx + q[0] / q[2] * self.fp, self.cy - q[1] / q[2] * self.fp]
        }
    }
    fn ok(&self, q: V3) -> bool {
        self.ortho || q[2] > NR
    }
    fn pt(&self, p: V3) -> Option<[f32; 2]> {
        let q = self.q(p);
        self.ok(q).then(|| self.s(q))
    }
    fn line(&self, a: V3, b: V3) -> Option<[f32; 4]> {
        let (mut qa, mut qb) = (self.q(a), self.q(b));
        if !self.ortho {
            if qa[2] < NR && qb[2] < NR {
                return None;
            }
            let lerp = |p: V3, o: V3| {
                let k = (NR - p[2]) / (o[2] - p[2]);
                [p[0] + (o[0] - p[0]) * k, p[1] + (o[1] - p[1]) * k, NR]
            };
            if qa[2] < NR {
                qa = lerp(qa, qb);
            } else if qb[2] < NR {
                qb = lerp(qb, qa);
            }
        }
        let (sa, sb) = (self.s(qa), self.s(qb));
        Some([sa[0], sa[1], sb[0], sb[1]])
    }
    fn poly(&self, pts: &[V3]) -> Option<Vec<[f32; 2]>> {
        let qs: Vec<V3> = pts.iter().map(|p| self.q(*p)).collect();
        let mut out = vec![];
        for i in 0..qs.len() {
            let (a, b) = (qs[i], qs[(i + 1) % qs.len()]);
            let (ia, ib) = (self.ok(a), self.ok(b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let k = (NR - a[2]) / (b[2] - a[2]);
                out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, NR]);
            }
        }
        (out.len() >= 3).then(|| out.into_iter().map(|q| self.s(q)).collect())
    }
}

// ───────────────────────── app state ─────────────────────────
#[derive(Clone)]
struct Snap {
    pos: [V3; 3],
    rot: V3,
    scl: V3,
    hidden: [bool; 3],
    deleted: [bool; 3],
    sel: Option<usize>,
    cv: [V3; 8],
    kf: [BTreeMap<i32, V3>; 3],
}
#[derive(Clone)]
struct Modal {
    obj: bool,
    mode: char,
    ax: i32,
    start: [f32; 2],
    i: usize,
    pos: V3,
    rot: V3,
    scl: V3,
    cv: [V3; 8],
    sel: Vec<usize>,
}
#[derive(Clone, Copy)]
enum Drag {
    Orbit,
    Giz,
    Pan,
    Zoom,
    Sculpt,
    Annot,
    Slide(&'static str, f32, f32, u8, f32, f32),
    Num(u8, u8, f32, f32),
    Scrub(f32, f32),
}
struct GAx {
    x: f32,
    y: f32,
    r: f32,
    d: V3,
    l: &'static str,
    col: u32,
    pos: bool,
    z: f32,
}

struct Blender {
    focus: FocusHandle,
    tab: usize,
    sel: Option<usize>,
    hidden: [bool; 3],
    deleted: [bool; 3],
    pos: [V3; 3],
    rot: V3,
    scl: V3,
    view: View,
    tool: usize,
    frame: i32,
    playing: i32,
    acc: f32,
    last_tick: Instant,
    cursor: V3,
    kf: [BTreeMap<i32, V3>; 3],
    kf_frame: i32,
    modal: Option<Modal>,
    saved: Option<Snap>,
    edit: bool,
    evs: [bool; 8],
    cv: [V3; 8],
    sculpt: bool,
    brush: usize,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    pv: BTreeMap<String, f32>,
    sec: BTreeMap<&'static str, bool>,
    prop_tab: usize,
    rendered: bool,
    ann: Vec<Vec<[f32; 2]>>,
    meas: Vec<V3>,
    snap: bool,
    shelf: usize,
    toast: Option<(String, Instant)>,
    help: bool,
    menu: Option<(usize, f32, f32)>,
    dd: Option<(&'static str, &'static [&'static str], R4)>,
    hits: Vec<(R4, Act)>,
    mouse: [f32; 2],
    last: [f32; 2],
    mv: f32,
    vp: Option<R4>,
    drag: Option<Drag>,
    gz_axis: Option<V3>,
}

impl Blender {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            tab: 0,
            sel: Some(1),
            hidden: [false; 3],
            deleted: [false; 3],
            pos: [CAMP, [0.0; 3], LITP],
            rot: [0.0; 3],
            scl: [1.0; 3],
            view: View::new(),
            tool: 0,
            frame: 1,
            playing: 0,
            acc: 0.0,
            last_tick: Instant::now(),
            cursor: [0.0; 3],
            kf: [BTreeMap::new(), BTreeMap::new(), BTreeMap::new()],
            kf_frame: 0,
            modal: None,
            saved: None,
            edit: false,
            evs: [false; 8],
            cv: CV0,
            sculpt: false,
            brush: 0,
            undo: vec![],
            redo: vec![],
            pv: BTreeMap::new(),
            sec: BTreeMap::new(),
            prop_tab: 1,
            rendered: false,
            ann: vec![],
            meas: vec![],
            snap: false,
            shelf: 0,
            toast: Some(("Welcome — press F1 for shortcuts".to_string(), Instant::now())),
            help: false,
            menu: None,
            dd: None,
            hits: vec![],
            mouse: [0.0; 2],
            last: [0.0; 2],
            mv: 0.0,
            vp: None,
            drag: None,
            gz_axis: None,
        }
    }

    fn say(&mut self, m: impl Into<String>) {
        self.toast = Some((m.into(), Instant::now()));
    }
    fn gv(&self, k: &str, d: f32) -> f32 {
        *self.pv.get(k).unwrap_or(&d)
    }
    fn sv(&mut self, k: &str, v: f32) {
        self.pv.insert(k.to_string(), v);
    }
    fn hov(&self, r: R4) -> bool {
        inr(r, self.mouse)
    }
    fn visible(&self, i: usize) -> bool {
        !self.hidden[i] && !self.deleted[i]
    }
    fn editing(&self) -> bool {
        self.edit && self.sel == Some(1) && self.visible(1)
    }
    fn sculpt_ok(&self) -> bool {
        self.sculpt && self.sel == Some(1) && self.visible(1)
    }
    fn set_frame(&mut self, f: i32) {
        self.frame = f.clamp(1, 250);
    }

    // ── undo / redo / scene ──
    fn snapshot(&self) -> Snap {
        Snap { pos: self.pos, rot: self.rot, scl: self.scl, hidden: self.hidden, deleted: self.deleted, sel: self.sel, cv: self.cv, kf: self.kf.clone() }
    }
    fn apply_snap(&mut self, s: Snap) {
        self.pos = s.pos;
        self.rot = s.rot;
        self.scl = s.scl;
        self.hidden = s.hidden;
        self.deleted = s.deleted;
        self.sel = s.sel;
        self.cv = s.cv;
        self.kf = s.kf;
    }
    fn push_undo(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    fn undo_step(&mut self) {
        match self.undo.pop() {
            Some(s) => {
                let cur = self.snapshot();
                self.redo.push(cur);
                self.apply_snap(s);
                self.say("Undo");
            }
            None => self.say("Nothing to undo"),
        }
    }
    fn redo_step(&mut self) {
        match self.redo.pop() {
            Some(s) => {
                let cur = self.snapshot();
                self.undo.push(cur);
                self.apply_snap(s);
                self.say("Redo");
            }
            None => self.say("Nothing to redo"),
        }
    }
    fn reset_scene(&mut self) {
        self.ann.clear();
        self.meas.clear();
        self.undo.clear();
        self.redo.clear();
        self.sculpt = false;
        self.edit = false;
        self.evs = [false; 8];
        self.modal = None;
        self.cv = CV0;
        self.kf = [BTreeMap::new(), BTreeMap::new(), BTreeMap::new()];
        self.kf_frame = 0;
        self.sel = Some(1);
        self.hidden = [false; 3];
        self.deleted = [false; 3];
        self.pos = [CAMP, [0.0; 3], LITP];
        self.rot = [0.0; 3];
        self.scl = [1.0; 3];
        self.cursor = [0.0; 3];
        self.view = View::new();
        self.frame = 1;
        self.playing = 0;
    }
    fn save_scene(&mut self) {
        self.saved = Some(self.snapshot());
        self.say("Saved");
    }
    fn open_scene(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                self.apply_snap(s);
                self.edit = false;
                self.modal = None;
                self.kf_frame = 0;
                self.say("Opened saved scene");
            }
            None => self.say("Nothing saved yet"),
        }
    }
    fn switch_tab(&mut self, i: usize) {
        self.tab = i;
        self.sculpt = i == 2 && self.visible(1);
        if self.sculpt {
            self.edit = false;
        }
        if i == 1 && self.sel == Some(1) && self.visible(1) {
            self.edit = true;
            self.sculpt = false;
        } else if i != 1 {
            self.edit = false;
        }
        self.prop_tab = match i { 0 | 4 => 1, 1 => 6, 2 => 0, _ => 5 };
        self.view.shading = match i { 3 => 2, 4 => 3, _ => 1 };
    }
    fn set_mode(&mut self, m: u8) {
        if m != 0 && (self.sel != Some(1) || self.deleted[1]) {
            self.say("Select the Cube first");
            return;
        }
        self.modal = None;
        self.edit = m == 1;
        self.sculpt = m == 2;
        self.say(["Object Mode", "Edit Mode - click vertices, G grab, A select all", "Sculpt Mode - X Draw, C Clay, S Smooth, G Grab"][m as usize]);
    }
    fn delete_sel(&mut self) {
        if let Some(s) = self.sel {
            self.push_undo();
            self.deleted[s] = true;
            self.sel = None;
            self.say(format!("Deleted {}", NAMES[s]));
        }
    }
    fn add_obj(&mut self, i: usize) {
        if self.deleted[i] {
            self.push_undo();
            self.deleted[i] = false;
            self.hidden[i] = false;
            self.sel = Some(i);
            self.say(format!("{} added", NAMES[i]));
        } else {
            self.say(format!("{} is already in the scene", NAMES[i]));
        }
    }
    fn clear_xf(&mut self, which: usize) {
        let Some(s) = self.sel else {
            self.say("Nothing selected");
            return;
        };
        match which {
            0 => {
                self.pos[s] = [CAMP, [0.0; 3], LITP][s];
                self.say("Location cleared");
            }
            1 if s == 1 => {
                self.rot = [0.0; 3];
                self.say("Rotation cleared");
            }
            2 if s == 1 => {
                self.scl = [1.0; 3];
                self.say("Scale cleared");
            }
            _ => self.say("Only the Cube has rotation and scale"),
        }
    }
    fn sel_next(&mut self) {
        let vis: Vec<usize> = (0..3).filter(|i| self.visible(*i)).collect();
        if !vis.is_empty() {
            let n = vis.iter().position(|i| Some(*i) == self.sel).map(|k| (k + 1) % vis.len()).unwrap_or(0);
            self.sel = Some(vis[n]);
        }
    }
    fn exec(&mut self, cmd: Cmd, cx: &mut App) {
        match cmd {
            Cmd::New => {
                self.reset_scene();
                self.say("Scene reset");
            }
            Cmd::Save => self.save_scene(),
            Cmd::Open => self.open_scene(),
            Cmd::Quit => cx.quit(),
            Cmd::Undo => self.undo_step(),
            Cmd::Redo => self.redo_step(),
            Cmd::HideSel => {
                if let Some(s) = self.sel {
                    self.hidden[s] = true;
                    self.sel = None;
                }
            }
            Cmd::HideUns => {
                if let Some(s) = self.sel {
                    for i in 0..3 {
                        if i != s {
                            self.hidden[i] = true;
                        }
                    }
                }
            }
            Cmd::Deselect => self.sel = None,
            Cmd::UnhideAll => self.hidden = [false; 3],
            Cmd::Restore => self.deleted = [false; 3],
            Cmd::Render => {
                self.switch_tab(4);
                self.rendered = true;
                self.say("Render finished");
            }
            Cmd::Start => self.set_frame(1),
            Cmd::End => self.set_frame(250),
            Cmd::Play => self.playing = if self.playing == 0 { 1 } else { 0 },
            Cmd::Wire => self.view.shading = if self.view.shading == 0 { 1 } else { 0 },
            Cmd::Xray => self.view.xray = !self.view.xray,
            Cmd::Overlays => self.view.overlays = !self.view.overlays,
            Cmd::Gizmo => self.view.gizmo = !self.view.gizmo,
            Cmd::ResetView => {
                let sh = self.view.shading;
                self.view = View { shading: sh, ..View::new() };
            }
            Cmd::Frame => self.frame_selected(),
            Cmd::Help => self.help = !self.help,
            Cmd::ModeObject => self.set_mode(0),
            Cmd::ModeEdit => self.set_mode(1),
            Cmd::ModeSculpt => self.set_mode(2),
            Cmd::Del => self.delete_sel(),
            Cmd::ClearLoc => self.clear_xf(0),
            Cmd::ClearRot => self.clear_xf(1),
            Cmd::ClearScl => self.clear_xf(2),
            Cmd::Snap => {
                self.snap = !self.snap;
                self.say(if self.snap { "Snap On" } else { "Snap Off" });
            }
            Cmd::SelObj(i) => {
                if !self.deleted[i] {
                    self.hidden[i] = false;
                    self.sel = Some(i);
                }
            }
            Cmd::AddObj(i) => self.add_obj(i),
            Cmd::SelNext => self.sel_next(),
        }
    }

    // ── keyframes ──
    fn toggle_key(&mut self) {
        match self.sel {
            Some(i) if !self.deleted[i] => {
                self.push_undo();
                let f = self.frame;
                if self.kf[i].remove(&f).is_some() {
                    self.say(format!("Removed keyframe on {} @ {}", NAMES[i], f));
                } else {
                    let p = self.pos[i];
                    self.kf[i].insert(f, p);
                    self.say(format!("Keyframe on {} @ {}", NAMES[i], f));
                }
            }
            _ => self.say("Select an object first"),
        }
    }
    fn eval_keys(&mut self) {
        let f = self.frame;
        for i in 0..3 {
            let k = &self.kf[i];
            let (Some(first), Some(last)) = (k.iter().next(), k.iter().next_back()) else { continue };
            let v: V3 = if f <= *first.0 {
                *first.1
            } else if f >= *last.0 {
                *last.1
            } else {
                match (k.range(..=f).next_back(), k.range(f..).next()) {
                    (Some(a), Some(b)) if a.0 != b.0 => {
                        let t = (f - *a.0) as f32 / (*b.0 - *a.0) as f32;
                        [0, 1, 2].map(|n: usize| a.1[n] + (b.1[n] - a.1[n]) * t)
                    }
                    (Some(a), _) => *a.1,
                    _ => continue,
                }
            };
            self.pos[i] = v;
        }
    }
    fn tick(&mut self, window: &mut Window) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        if self.playing != 0 {
            self.acc += dt;
            while self.acc >= 1.0 / 24.0 {
                self.acc -= 1.0 / 24.0;
                let n = self.frame + self.playing;
                self.frame = if n > 250 { 1 } else if n < 1 { 250 } else { n };
            }
            window.request_animation_frame();
        }
        if self.kf_frame != self.frame {
            self.kf_frame = self.frame;
            self.eval_keys();
        }
        let age = self.toast.as_ref().map(|(_, t)| t.elapsed().as_secs_f32());
        match age {
            Some(a) if a > 1.8 => self.toast = None,
            Some(_) => window.request_animation_frame(),
            None => {}
        }
    }

    // ── scene math ──
    fn cube_t(&self, a: V3) -> V3 {
        let s = [a[0] * self.scl[0], a[1] * self.scl[1], a[2] * self.scl[2]];
        add(rotv(s, self.rot), self.pos[1])
    }
    fn cam_orient(&self) -> (f32, f32, f32) {
        let p = self.pos[0];
        let d = dot(p, p).sqrt().max(1e-3);
        (p[0].atan2(-p[1]), (p[2] / d).asin(), d)
    }
    fn proj(&self, r: R4) -> Proj {
        let v = &self.view;
        let (yaw, pit, dist, t) = if v.cam {
            let (y, p, d) = self.cam_orient();
            (y, p, d, [0.0; 3])
        } else {
            (v.yaw, v.pit, v.dist, v.t)
        };
        let b = basis(yaw, pit);
        let e = add(t, mul(b.ph, dist));
        let fw = (r[2] * 0.88).min((r[3] - 40.0) * 0.88 * 16.0 / 9.0);
        let fp = if v.cam { fw / 0.72 } else { 1.389 * r[2].max(r[3]) * v.zoom };
        Proj { e, b, fp, cx: r[0] + r[2] / 2.0, cy: r[1] + r[3] / 2.0, ortho: v.ortho && !v.cam, dist }
    }
    fn unproject(&self, r: R4, p: [f32; 2]) -> Option<V3> {
        let pr = self.proj(r);
        let (o, d) = if pr.ortho {
            let a = (p[0] - pr.cx) * pr.dist / pr.fp;
            let b = -(p[1] - pr.cy) * pr.dist / pr.fp;
            ([0, 1, 2].map(|i| pr.e[i] + pr.b.r[i] * a + pr.b.u[i] * b), pr.b.f)
        } else {
            let a = (p[0] - pr.cx) / pr.fp;
            let b = -(p[1] - pr.cy) / pr.fp;
            (pr.e, [0, 1, 2].map(|i| pr.b.r[i] * a + pr.b.u[i] * b + pr.b.f[i]))
        };
        if d[2].abs() < 1e-4 {
            return None;
        }
        let t0 = -o[2] / d[2];
        (t0 > 0.0 || pr.ortho).then(|| [0, 1, 2].map(|i| o[i] + d[i] * t0))
    }
    fn world_normals(&self, verts: &[V3]) -> [V3; 6] {
        let mut mc = [0.0_f32; 3];
        for v in verts {
            mc = add(mc, *v);
        }
        mc = mul(mc, 1.0 / verts.len().max(1) as f32);
        let mut out = [[0.0_f32; 3]; 6];
        for (i, f) in CF.iter().enumerate() {
            let (a, b, c2, d) = (verts[f[0]], verts[f[1]], verts[f[2]], verts[f[3]]);
            let (e1, e2) = (sub(c2, a), sub(d, b));
            let mut n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = dot(n, n).sqrt().max(1e-9);
            n = mul(n, 1.0 / l);
            let cen = mul(add(add(a, b), add(c2, d)), 0.25);
            if dot(n, sub(cen, mc)) < 0.0 {
                n = mul(n, -1.0);
            }
            out[i] = n;
        }
        out
    }
    fn frame_selected(&mut self) {
        self.view.t = self.sel.map(|i| self.pos[i]).unwrap_or([0.0; 3]);
        self.view.zoom = if self.sel.is_some() { 2.9 } else { 1.0 };
    }
    fn snap_view(&mut self, d: V3) {
        let v = &mut self.view;
        v.cam = false;
        v.ortho = true;
        if d[2] != 0.0 {
            v.yaw = 0.0;
            v.pit = if d[2] > 0.0 { PI / 2.0 } else { -PI / 2.0 };
        } else {
            v.yaw = d[0].atan2(-d[1]);
            v.pit = 0.0;
        }
    }
    fn toggle_cam(&mut self) {
        self.view.cam = !self.view.cam;
        self.view.ortho = false;
    }
    fn pick(&self, r: R4, p: [f32; 2]) -> Option<usize> {
        let pr = self.proj(r);
        let mut best: Option<(usize, f32)> = None;
        let mut offer = |i: usize, z: f32| {
            if best.is_none_or(|b| z < b.1) {
                best = Some((i, z));
            }
        };
        if self.visible(1) {
            let qs: Vec<V3> = self.cv.iter().map(|v| pr.q(self.cube_t(*v))).collect();
            if qs.iter().all(|q| pr.ok(*q)) {
                let sp: Vec<[f32; 2]> = qs.iter().map(|q| pr.s(*q)).collect();
                let (x0, x1) = (sp.iter().map(|a| a[0]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[0]).fold(f32::MIN, f32::max));
                let (y0, y1) = (sp.iter().map(|a| a[1]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[1]).fold(f32::MIN, f32::max));
                if p[0] >= x0 - 2.0 && p[0] <= x1 + 2.0 && p[1] >= y0 - 2.0 && p[1] <= y1 + 2.0 {
                    offer(1, pr.q(self.pos[1])[2]);
                }
            }
        }
        if self.visible(2) && !self.view.cam {
            let q = pr.q(self.pos[2]);
            if pr.ok(q) {
                let s = pr.s(q);
                let rr = (0.22 * pr.fp / if pr.ortho { pr.dist } else { q[2] }).max(4.0);
                if (s[0] - p[0]).hypot(s[1] - p[1]) <= (rr * 2.2).max(10.0) {
                    offer(2, q[2] - 50.0);
                }
            }
        }
        if self.visible(0) && !self.view.cam {
            let (y, pi, _) = self.cam_orient();
            let cb = basis(y, pi);
            let k = |a: f32, b: f32, z: f32| [0, 1, 2].map(|i| self.pos[0][i] + cb.r[i] * a + cb.u[i] * b + cb.f[i] * z);
            let pts = [k(0., 0., 0.), k(-0.75, 0.42, 1.4), k(0.75, 0.42, 1.4), k(0.75, -0.42, 1.4), k(-0.75, -0.42, 1.4)];
            let sp: Vec<[f32; 2]> = pts.iter().filter_map(|q| pr.pt(*q)).collect();
            if sp.len() == 5 {
                let (x0, x1) = (sp.iter().map(|a| a[0]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[0]).fold(f32::MIN, f32::max));
                let (y0, y1) = (sp.iter().map(|a| a[1]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[1]).fold(f32::MIN, f32::max));
                if p[0] >= x0 - 2.0 && p[0] <= x1 + 2.0 && p[1] >= y0 - 2.0 && p[1] <= y1 + 2.0 {
                    offer(0, pr.q(self.pos[0])[2] - 50.0);
                }
            }
        }
        best.map(|b| b.0)
    }

    // ── edit mode ──
    fn edit_topo(&self, pr: &Proj) -> ([bool; 8], Vec<(usize, usize)>) {
        let verts: Vec<V3> = self.cv.iter().map(|q| self.cube_t(*q)).collect();
        let mut vis = [false; 8];
        let wn = self.world_normals(&verts);
        let mut seen = HashSet::new();
        let mut edges = vec![];
        for (i, f) in CF.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 0.25);
            let n = wn[i];
            let front = if pr.ortho { dot(n, pr.b.ph) > 0.0 } else { dot(n, sub(pr.e, cen)) > 0.0 };
            if !(front || self.view.xray) {
                continue;
            }
            for j in 0..4 {
                let (a, b) = (f[j], f[(j + 1) % 4]);
                vis[a] = true;
                if seen.insert((a.min(b), a.max(b))) {
                    edges.push((a, b));
                }
            }
        }
        (vis, edges)
    }
    fn edit_click(&mut self, r: R4, pt: [f32; 2], shift: bool) {
        let pr = self.proj(r);
        let (vis, _) = self.edit_topo(&pr);
        let mut best: Option<(usize, f32)> = None;
        for k in 0..8 {
            if !vis[k] {
                continue;
            }
            let q = pr.q(self.cube_t(self.cv[k]));
            if !pr.ok(q) {
                continue;
            }
            let s = pr.s(q);
            let dd = (s[0] - pt[0]).hypot(s[1] - pt[1]);
            if dd <= 9.0 && best.is_none_or(|b| dd < b.1) {
                best = Some((k, dd));
            }
        }
        match best {
            Some((k, _)) => {
                if shift {
                    self.evs[k] = !self.evs[k];
                } else {
                    self.evs = [false; 8];
                    self.evs[k] = true;
                }
            }
            None => {
                if !shift {
                    self.evs = [false; 8];
                }
            }
        }
    }

    // ── modal G / R / S ──
    fn modal_start(&mut self, mode: char) {
        let nm = match mode { 'g' => "Move", 'r' => "Rotate", _ => "Scale" };
        if self.edit {
            let sel: Vec<usize> = (0..8).filter(|k| self.evs[*k]).collect();
            if sel.is_empty() {
                self.say("Select a vertex first");
                return;
            }
            self.push_undo();
            self.modal = Some(Modal { obj: false, mode, ax: -1, start: self.mouse, i: 1, pos: self.pos[1], rot: self.rot, scl: self.scl, cv: self.cv, sel });
        } else {
            let Some(i) = self.sel else { return };
            if !self.visible(i) {
                return;
            }
            if mode != 'g' && i != 1 {
                self.say("Only the Cube has rotation and scale");
                return;
            }
            self.push_undo();
            self.modal = Some(Modal { obj: true, mode, ax: -1, start: self.mouse, i, pos: self.pos[i], rot: self.rot, scl: self.scl, cv: self.cv, sel: vec![] });
        }
        self.say(format!("{nm} - X / Y / Z axis, click or Enter confirm, Esc cancel"));
    }
    fn modal_update(&mut self) {
        let (Some(m), Some(area)) = (self.modal.clone(), self.vp) else { return };
        let d = [self.mouse[0] - m.start[0], self.mouse[1] - m.start[1]];
        let pr = self.proj(area);
        let t = d[0] - d[1];
        if m.mode == 'g' {
            let at = if m.obj { m.pos } else { self.pos[1] };
            let depth = (if pr.ortho { pr.dist } else { pr.q(at)[2] }).max(0.05);
            let k = depth / pr.fp;
            let mut w = [0, 1, 2].map(|n: usize| pr.b.r[n] * d[0] * k - pr.b.u[n] * d[1] * k);
            if m.ax >= 0 {
                for n in 0..3usize {
                    if n as i32 != m.ax {
                        w[n] = 0.0;
                    }
                }
            }
            if m.obj {
                let mut np = add(m.pos, w);
                if self.snap {
                    np = np.map(|v| (v * 4.0).round() / 4.0);
                }
                self.pos[m.i] = np;
            } else {
                let l0 = rotinv(w, self.rot);
                let l = [l0[0] / self.scl[0], l0[1] / self.scl[1], l0[2] / self.scl[2]];
                for k2 in &m.sel {
                    self.cv[*k2] = add(m.cv[*k2], l);
                }
                if self.gv("prop_on", 0.0) > 0.5 {
                    let rad = self.gv("prop_r", 1.5).max(0.05);
                    for k2 in 0..8usize {
                        if m.sel.contains(&k2) {
                            continue;
                        }
                        let dmin = m.sel.iter().map(|s| {
                            let e = sub(m.cv[k2], m.cv[*s]);
                            dot(e, e).sqrt()
                        }).fold(f32::MAX, f32::min);
                        let tt = (1.0 - dmin / rad).clamp(0.0, 1.0);
                        self.cv[k2] = add(m.cv[k2], mul(l, tt * tt * (3.0 - 2.0 * tt)));
                    }
                }
            }
        } else if m.obj {
            if m.mode == 'r' {
                let ax = if m.ax >= 0 { m.ax as usize } else { 2 };
                self.rot = m.rot;
                let mut av = m.rot[ax] + t * 0.01;
                if self.snap {
                    let stp = 5.0 * D2R;
                    av = (av / stp).round() * stp;
                }
                self.rot[ax] = av;
            } else {
                let mut f = (t * 0.005 + 1.0).max(0.01);
                if self.snap {
                    f = ((f * 10.0).round() / 10.0).max(0.1);
                }
                let mut s = m.scl;
                for n in 0..3usize {
                    if m.ax < 0 || m.ax == n as i32 {
                        s[n] = (m.scl[n] * f).clamp(0.01, 100.0);
                    }
                }
                self.scl = s;
            }
        } else {
            let mut cen = [0.0_f32; 3];
            for s in &m.sel {
                cen = add(cen, m.cv[*s]);
            }
            cen = mul(cen, 1.0 / m.sel.len().max(1) as f32);
            for s in &m.sel {
                let o = sub(m.cv[*s], cen);
                let nv = if m.mode == 's' {
                    let f = (t * 0.005 + 1.0).max(0.01);
                    [0, 1, 2].map(|n: usize| if m.ax < 0 || m.ax == n as i32 { o[n] * f } else { o[n] })
                } else {
                    let mut rv = [0.0_f32; 3];
                    rv[if m.ax >= 0 { m.ax as usize } else { 2 }] = t * 0.01;
                    rotv(o, rv)
                };
                self.cv[*s] = add(cen, nv);
            }
        }
    }
    fn modal_end(&mut self, ok: bool) {
        if let Some(m) = self.modal.take() {
            if !ok {
                self.undo.pop();
                if m.obj {
                    self.pos[m.i] = m.pos;
                    self.rot = m.rot;
                    self.scl = m.scl;
                } else {
                    self.cv = m.cv;
                }
                self.say("Cancelled");
            }
        }
    }

    // ── sculpt ──
    fn sculpt_at(&mut self, area: R4, pt: [f32; 2], dl: [f32; 2]) {
        let pr = self.proj(area);
        let rad = self.gv("brush_size", 100.0).max(4.0);
        let k = (self.gv("brush_str", 0.5) * 4.0 * 0.03).min(0.4);
        let sg = if self.gv("dir", 0.0) > 0.5 { -1.0_f32 } else { 1.0 };
        let mut cen = [0.0_f32; 3];
        for v in &self.cv {
            cen = add(cen, *v);
        }
        cen = mul(cen, 1.0 / 8.0);
        let mut nv = self.cv;
        for i in 0..8usize {
            let q = pr.q(self.cube_t(self.cv[i]));
            if !pr.ok(q) {
                continue;
            }
            let s = pr.s(q);
            let dd = (s[0] - pt[0]).hypot(s[1] - pt[1]);
            if dd > rad {
                continue;
            }
            let t = 1.0 - dd / rad;
            let f = t * t * (3.0 - 2.0 * t);
            let o = sub(self.cv[i], cen);
            let l = dot(o, o).sqrt().max(1e-4);
            match self.brush {
                0 | 1 | 8 => {
                    if sg < 0.0 && l < 0.3 {
                        continue;
                    }
                    nv[i] = add(self.cv[i], mul(o, f * k * sg * 1.5 / l));
                }
                3 => nv[i] = add(self.cv[i], mul(sub(cen, self.cv[i]), (f * k * 2.0).min(1.0))),
                2 | 6 => {
                    let depth = (if pr.ortho { pr.dist } else { q[2] }).max(0.05);
                    let kk = depth / pr.fp;
                    let w = [0, 1, 2].map(|n: usize| pr.b.r[n] * dl[0] * kk - pr.b.u[n] * dl[1] * kk);
                    let l0 = rotinv(w, self.rot);
                    let lv = [l0[0] / self.scl[0], l0[1] / self.scl[1], l0[2] / self.scl[2]];
                    nv[i] = add(self.cv[i], mul(lv, f));
                }
                _ => {}
            }
            nv[i] = nv[i].map(|x| x.clamp(-4.0, 4.0));
        }
        self.cv = nv;
    }

    // ── gizmo ──
    fn gizmo_center(&self, r: R4) -> [f32; 2] {
        [r[0] + r[2] - 46.0, r[1] + 40.0]
    }
    fn gizmo_axes(&self, r: R4) -> Vec<GAx> {
        let v = &self.view;
        let (y, pi) = if v.cam {
            let (y, p, _) = self.cam_orient();
            (y, p)
        } else {
            (v.yaw, v.pit)
        };
        let b = basis(y, pi);
        let g = self.gizmo_center(r);
        let mut out = vec![];
        for (d, l, col) in [([1., 0., 0.], "X", 0xe8465a), ([0., 1., 0.], "Y", 0x8cc63e), ([0., 0., 1.], "Z", 0x3f8df0)] {
            for sg in [1.0_f32, -1.0] {
                let dd = mul(d, sg);
                out.push(GAx { x: g[0] + 22.0 * dot(dd, b.r), y: g[1] - 22.0 * dot(dd, b.u), r: if sg > 0.0 { 7.0 } else { 5.5 }, d: dd, l, col, pos: sg > 0.0, z: dot(dd, b.f) });
            }
        }
        out.sort_by(|a, b2| b2.z.total_cmp(&a.z));
        out
    }

    fn gizmo_on(&self, a: R4) -> bool {
        self.view.gizmo && a[2] > 150.0 && a[3] > 170.0
    }

    // ───────────────────────── scene drawing ─────────────────────────
    fn draw_scene(&self, d: &mut Dl, r: R4) {
        let v = &self.view;
        let pr = self.proj(r);
        if v.overlays {
            let ppu = pr.fp / pr.dist;
            let mut st = 1.0_f32;
            while st * ppu < 14.0 {
                st *= 10.0;
            }
            while st * ppu > 140.0 && st > 0.01 {
                st /= 10.0;
            }
            let ex = 40.0 * st;
            let fade = (pr.b.f[2].abs() * 6.0).clamp(0.0, 1.0);
            let (mut g1, mut g2) = (vec![], vec![]);
            for i in -40..=40 {
                if i == 0 {
                    continue;
                }
                let a = i as f32 * st;
                for (u, w2) in [([a, -ex, 0.], [a, ex, 0.]), ([-ex, a, 0.], [ex, a, 0.])] {
                    if let Some(l) = pr.line(u, w2) {
                        if i % 10 == 0 { g2.push(l) } else { g1.push(l) }
                    }
                }
            }
            d.lines(&g1, 0.6, ca(0x303030, fade));
            d.lines(&g2, 0.8, ca(0x3e3e3e, fade));
            if let Some(l) = pr.line([-ex, 0., 0.], [ex, 0., 0.]) {
                d.lines(&[l], 1.2, c(0x9a3a3a));
            }
            if let Some(l) = pr.line([0., -ex, 0.], [0., ex, 0.]) {
                d.lines(&[l], 1.2, c(0x4f8a38));
            }
        }
        let mut obs: Vec<(f32, u8)> = vec![];
        if self.visible(1) {
            obs.push((if self.editing() { -1e9 } else { pr.q(self.pos[1])[2] }, 1));
        }
        if v.overlays && !v.cam && self.visible(0) {
            obs.push((pr.q(self.pos[0])[2], 0));
        }
        if v.overlays && self.visible(2) {
            obs.push((pr.q(self.pos[2])[2], 2));
        }
        obs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in obs {
            match k {
                1 => {
                    self.draw_cube(d, &pr);
                    self.draw_edit(d, &pr);
                }
                0 => self.draw_camera(d, &pr),
                _ => self.draw_light(d, &pr),
            }
        }
        if let Some(x) = &self.modal {
            let ax = if x.mode == 'r' && x.ax < 0 { 2 } else { x.ax };
            if ax >= 0 {
                let mut e = [0.0_f32; 3];
                e[ax as usize] = 1.0;
                let org = if x.mode == 'g' && x.obj { x.pos } else { self.pos[x.i] };
                if let Some(l) = pr.line(sub(org, mul(e, 200.0)), add(org, mul(e, 200.0))) {
                    d.lines(&[l], 1.0, c([0xe8465a, 0x8cc63e, 0x3f8df0][ax as usize]));
                }
            }
        }
        if v.overlays {
            if let Some(s) = pr.pt(self.cursor) {
                d.ring(s, 6.5, 1.6, Hsla { a: 1.0, ..c(0xffffff) });
                let ring = Dl::circle_pts(s, 6.5);
                let segs: Vec<[f32; 4]> = (0..ring.len()).filter(|i| i % 2 == 0).map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    [a[0], a[1], b[0], b[1]]
                }).collect();
                d.lines(&segs, 1.6, c(0xe03a2a));
                let w = c(0xffffff);
                d.lines(&[[s[0] - 11., s[1], s[0] - 5., s[1]], [s[0] + 5., s[1], s[0] + 11., s[1]], [s[0], s[1] - 11., s[0], s[1] - 5.], [s[0], s[1] + 5., s[0], s[1] + 11.]], 1.2, w);
                d.circle(s, 1.2, w);
            }
            if self.sel == Some(1) && self.visible(1) {
                if let Some(s) = pr.pt(self.pos[1]) {
                    d.ring(s, 5.0, 1.2, c(0xff9a8a));
                    d.circle(s, 1.5, c(0xffffff));
                }
            }
        }
        if v.cam {
            let fw = (r[2] * 0.88).min((r[3] - 40.0) * 0.88 * 16.0 / 9.0);
            let fh = fw * 9.0 / 16.0;
            let (fx, fy) = (r[0] + r[2] / 2.0 - fw / 2.0, r[1] + r[3] / 2.0 - fh / 2.0);
            let dim = Hsla { a: 0.42, ..c(0x000000) };
            d.rect([r[0], r[1], r[2], fy - r[1]], 0.0, dim);
            d.rect([r[0], fy + fh, r[2], r[1] + r[3] - fy - fh], 0.0, dim);
            d.rect([r[0], fy, fx - r[0], fh], 0.0, dim);
            d.rect([fx + fw, fy, r[0] + r[2] - fx - fw, fh], 0.0, dim);
            d.frame([fx, fy, fw, fh], 0.0, 1.0, c(0x111111));
        }
    }

    fn draw_cube(&self, d: &mut Dl, pr: &Proj) {
        let v = &self.view;
        let verts: Vec<V3> = self.cv.iter().map(|q| self.cube_t(*q)).collect();
        let sel = self.sel == Some(1);
        let wn = self.world_normals(&verts);
        let mut faces: Vec<(usize, f32)> = vec![];
        for (i, f) in CF.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 0.25);
            let n = wn[i];
            let front = if pr.ortho { dot(n, pr.b.ph) > 0.0 } else { dot(n, sub(pr.e, cen)) > 0.0 };
            if front || v.xray {
                faces.push((i, f.iter().map(|k| pr.q(verts[*k])[2]).sum::<f32>()));
            }
        }
        faces.sort_by(|a, b| b.1.total_cmp(&a.1));
        let orange = c(0xf5792a);
        if v.shading != 0 {
            let mc = [self.gv("mr", 1.0), self.gv("mg", 0.62), self.gv("mb", 0.4)];
            for (i, _) in &faces {
                let n = wn[*i];
                let sh = dot([dot(n, pr.b.r), dot(n, pr.b.u), -dot(n, pr.b.f)], LV).max(0.0);
                let mut fc = match v.shading {
                    2 => {
                        let g = 178.0 + 58.0 * sh;
                        cf(g, g, g + 5.0)
                    }
                    3 => {
                        let g = 170.0 + 70.0 * sh;
                        cf(g * mc[0], g * mc[1], g * mc[2])
                    }
                    _ => {
                        let g = 96.0 + 66.0 * sh;
                        cf(g, g, g)
                    }
                };
                if v.xray {
                    fc.a = 0.28;
                }
                let pts: Vec<V3> = CF[*i].iter().map(|k| verts[*k]).collect();
                if let Some(poly) = pr.poly(&pts) {
                    d.poly(&poly, fc);
                }
            }
        }
        let mut seen = HashSet::new();
        let mut edges = vec![];
        for (i, _) in &faces {
            let f = CF[*i];
            for j in 0..4 {
                let (a, b) = (f[j], f[(j + 1) % 4]);
                if seen.insert((a.min(b), a.max(b))) {
                    if let Some(l) = pr.line(verts[a], verts[b]) {
                        edges.push(l);
                    }
                }
            }
        }
        let (w, col) = if v.shading == 0 {
            (if sel { 1.4 } else { 1.0 }, if sel { orange } else { c(0xc8c8c8) })
        } else if v.xray {
            (if sel { 1.2 } else { 0.9 }, if sel && v.overlays { orange } else { c(0xd0d0d0) })
        } else {
            (if sel { 1.6 } else { 0.8 }, if sel && v.overlays { orange } else { c(0x0a0a0a) })
        };
        d.lines(&edges, w, col);
    }

    fn draw_edit(&self, d: &mut Dl, pr: &Proj) {
        if !self.editing() {
            return;
        }
        let verts: Vec<V3> = self.cv.iter().map(|q| self.cube_t(*q)).collect();
        let (vis, edges) = self.edit_topo(pr);
        let segs: Vec<[f32; 4]> = edges.iter().filter_map(|(a, b)| pr.line(verts[*a], verts[*b])).collect();
        d.lines(&segs, 1.0, c(0xf2f2f2));
        for k in 0..8 {
            if !vis[k] {
                continue;
            }
            if let Some(s) = pr.pt(verts[k]) {
                if self.evs[k] {
                    d.circle(s, 4.2, c(0xffffff));
                    d.circle(s, 3.2, c(0xffa028));
                } else {
                    d.circle(s, 3.0, c(0xbbbbbb));
                    d.circle(s, 2.3, c(0x101010));
                }
            }
        }
    }

    fn draw_camera(&self, d: &mut Dl, pr: &Proj) {
        let (y, pi, _) = self.cam_orient();
        let cb = basis(y, pi);
        let pos = self.pos[0];
        let k = |a: f32, b: f32, z: f32| [0, 1, 2].map(|i| pos[i] + cb.r[i] * a + cb.u[i] * b + cb.f[i] * z);
        let sel = self.sel == Some(0);
        let col = if sel { c(0xe8a04c) } else { c(0x8a8a8a) };
        let (hw, hh, dz) = (0.75, 0.42, 1.4);
        let fc = [k(-hw, hh, dz), k(hw, hh, dz), k(hw, -hh, dz), k(-hw, -hh, dz)];
        let ap = k(0., 0., 0.);
        let mut fl = col;
        fl.a = 0.07;
        for i in 0..4 {
            if let Some(poly) = pr.poly(&[ap, fc[i], fc[(i + 1) % 4]]) {
                d.poly(&poly, fl);
            }
        }
        fl.a = 0.12;
        if let Some(poly) = pr.poly(&fc) {
            d.poly(&poly, fl);
        }
        let mut segs: Vec<[f32; 4]> = vec![];
        for q in fc {
            if let Some(l) = pr.line(ap, q) {
                segs.push(l);
            }
        }
        for i in 0..4 {
            if let Some(l) = pr.line(fc[i], fc[(i + 1) % 4]) {
                segs.push(l);
            }
        }
        let tri = [k(-0.34, hh + 0.08, dz), k(0.34, hh + 0.08, dz), k(0.0, hh + 0.42, dz)];
        if let Some(poly) = pr.poly(&tri) {
            let mut tc = col;
            tc.a = 0.8;
            d.poly(&poly, tc);
        }
        for i in 0..3 {
            if let Some(l) = pr.line(tri[i], tri[(i + 1) % 3]) {
                segs.push(l);
            }
        }
        d.lines(&segs, 1.2, col);
        if let Some(s) = pr.pt(ap) {
            d.circle(s, 1.7, col);
        }
    }

    fn draw_light(&self, d: &mut Dl, pr: &Proj) {
        let q = pr.q(self.pos[2]);
        if !pr.ok(q) {
            return;
        }
        let s = pr.s(q);
        let rr = (0.22 * pr.fp / if pr.ortho { pr.dist } else { q[2] }).max(4.0);
        let col = if self.sel == Some(2) { c(0xf0b84e) } else { c(0x9a8450) };
        d.circle(s, rr * 2.8, ca(0xf4cf6a, 0.09));
        let gd = [self.pos[2][0], self.pos[2][1], 0.0];
        if let (Some(a), Some(b)) = (pr.pt(self.pos[2]), pr.pt(gd)) {
            d.dashed(a, b, 0.8, Hsla { a: 0.7, ..col }, 2.0);
            d.ring(b, 2.0, 0.8, Hsla { a: 0.7, ..col });
        }
        d.circle(s, rr, ca(0x1b1b1b, 0.6));
        d.ring(s, rr, 1.3, col);
        d.circle(s, rr * 0.38, col);
        let segs: Vec<[f32; 4]> = (0..8).map(|i| {
            let a = i as f32 * PI / 4.0;
            let (cs, sn) = (a.cos(), a.sin());
            [s[0] + cs * rr * 1.45, s[1] + sn * rr * 1.45, s[0] + cs * rr * 1.95, s[1] + sn * rr * 1.95]
        }).collect();
        d.lines(&segs, 1.1, col);
    }
}

// ───────────────────────── UI pieces ─────────────────────────
fn tool_icon(d: &mut Dl, i: usize, m: [f32; 2], col: Hsla) {
    let p = |x: f32, y: f32| [m[0] + x, m[1] + y];
    let seg = |a: [f32; 2], b: [f32; 2]| [a[0], a[1], b[0], b[1]];
    match i {
        0 => d.poly(&[p(-4., -5.), p(5., 0.), p(1., 1.), p(3., 6.), p(0.5, 6.5), p(-1., 2.), p(-4., 4.)], col),
        1 => {
            d.ring(m, 4.5, 1.3, col);
            d.lines(&[seg(p(-7., 0.), p(-3., 0.)), seg(p(3., 0.), p(7., 0.)), seg(p(0., -7.), p(0., -3.)), seg(p(0., 3.), p(0., 7.))], 1.3, col);
        }
        2 => {
            d.lines(&[seg(p(-6., 0.), p(6., 0.)), seg(p(0., -6.), p(0., 6.))], 1.3, col);
            d.tri(p(6., 0.), 2.0, 1.0, col);
            d.tri(p(-6., 0.), 2.0, -1.0, col);
        }
        3 => {
            let pts: Vec<[f32; 2]> = (0..=14).map(|k| {
                let a = -0.3 + k as f32 / 14.0 * 4.6;
                p(a.cos() * 5.0, a.sin() * 5.0)
            }).collect();
            let segs: Vec<[f32; 4]> = pts.windows(2).map(|w| seg(w[0], w[1])).collect();
            d.lines(&segs, 1.3, col);
            d.circle(m, 1.3, col);
        }
        4 => {
            d.frame([m[0] - 5.0, m[1] - 2.0, 7.0, 7.0], 0.0, 1.3, col);
            d.line(p(2., -2.), p(6., -6.), 1.3, col);
        }
        6 => {
            d.line(p(-5., 5.), p(3., -3.), 1.3, col);
            d.line(p(3., -3.), p(5., -5.), 2.2, col);
        }
        7 => {
            d.frame([m[0] - 6.5, m[1] - 3.0, 13.0, 6.0], 0.0, 1.3, col);
            for k in 0..4 {
                let x = -3.5 + k as f32 * 2.3;
                d.line(p(x, -3.), p(x, 0.), 1.0, col);
            }
        }
        8 => {
            d.frame([m[0] - 5.0, m[1] - 3.0, 8.0, 8.0], 0.0, 1.3, col);
            d.lines(&[seg(p(2., -6.), p(2., -2.)), seg(p(0., -4.), p(4., -4.))], 1.3, col);
        }
        _ => {
            d.frame([m[0] - 3.5, m[1] - 3.5, 7.0, 7.0], 0.0, 1.3, col);
            d.lines(&[seg(p(0., -4.), p(0., -7.)), seg(p(0., 4.), p(0., 7.)), seg(p(-4., 0.), p(-7., 0.)), seg(p(4., 0.), p(7., 0.))], 1.3, col);
        }
    }
}

fn menu_items(id: usize) -> Vec<(&'static str, &'static str, Cmd)> {
    match id {
        0 => vec![("New / Reset Scene", "Ctrl N", Cmd::New), ("Save", "Ctrl S", Cmd::Save), ("Open Saved", "Ctrl O", Cmd::Open), ("Quit", "", Cmd::Quit)],
        1 => vec![("Undo", "Ctrl Z", Cmd::Undo), ("Redo", "Ctrl Shift Z", Cmd::Redo), ("Hide Selected", "H", Cmd::HideSel), ("Hide Unselected", "Shift H", Cmd::HideUns), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Deselect All", "Alt A", Cmd::Deselect), ("Restore Deleted", "", Cmd::Restore)],
        2 => vec![("Render Image", "F12", Cmd::Render), ("Jump to Start", "", Cmd::Start), ("Jump to End", "", Cmd::End), ("Play / Pause", "Space", Cmd::Play)],
        3 => vec![("Wireframe", "Shift Z", Cmd::Wire), ("X-Ray", "Alt Z", Cmd::Xray), ("Overlays", "Shift Alt Z", Cmd::Overlays), ("Gizmo", "", Cmd::Gizmo), ("Reset View", "Home", Cmd::ResetView)],
        4 => vec![("Keyboard Shortcuts", "F1", Cmd::Help)],
        10 => vec![("Object Mode", "Tab", Cmd::ModeObject), ("Edit Mode", "Tab", Cmd::ModeEdit), ("Sculpt Mode", "", Cmd::ModeSculpt)],
        11 => vec![("Solid / Wireframe", "Shift Z", Cmd::Wire), ("X-Ray", "Alt Z", Cmd::Xray), ("Overlays", "", Cmd::Overlays), ("Gizmo", "", Cmd::Gizmo), ("Frame Selected", ".", Cmd::Frame), ("Reset View", "Home", Cmd::ResetView)],
        12 => vec![("Camera", "", Cmd::SelObj(0)), ("Cube", "", Cmd::SelObj(1)), ("Light", "", Cmd::SelObj(2)), ("Next", "Tab", Cmd::SelNext), ("None", "Alt A", Cmd::Deselect)],
        13 => vec![("Camera", "", Cmd::AddObj(0)), ("Cube", "", Cmd::AddObj(1)), ("Light", "", Cmd::AddObj(2))],
        _ => vec![("Hide", "H", Cmd::HideSel), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Delete", "X", Cmd::Del), ("Clear Location", "Alt G", Cmd::ClearLoc), ("Clear Rotation", "Alt R", Cmd::ClearRot), ("Clear Scale", "Alt S", Cmd::ClearScl), ("Snap On / Off", "Shift Tab", Cmd::Snap)],
    }
}

impl Blender {
    fn hbtn(&self, d: &mut Dl, x: f32, y: f32, s: &str, a: Act, on: bool) -> f32 {
        let w = s.len() as f32 * 6.2 + 16.0;
        let r = [x, y, w, 16.0];
        let hv = self.hov(r);
        d.rect(r, 3.0, if on { c(0x3d6fe0) } else if hv { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(x + w / 2.0, y + 8.0, s, 10.0, c(0xdddddd), 1);
        d.hit(r, a);
        x + w + 3.0
    }
    fn hmenu(&self, d: &mut Dl, x: f32, y: f32, s: &str, id: usize) -> f32 {
        let w = s.len() as f32 * 6.4 + 14.0;
        let r = [x, y, w, 16.0];
        if self.menu.map(|m| m.0) == Some(id) {
            d.rect(r, 3.0, c(0x3d6fe0));
        } else if self.hov(r) {
            d.rect(r, 3.0, c(0x2f2f2f));
        }
        d.text(x + w / 2.0, y + 8.0, s, 10.5, c(0xe0e0e0), 1);
        d.hit(r, Act::Menu(id, x, y + 18.0));
        x + w + 2.0
    }

    fn build(&mut self, w: f32, h: f32) -> Dl {
        let mut d = Dl::new();
        d.rect([0.0, 0.0, w, h], 0.0, c(0x181818));
        // menu bar + workspace tabs
        d.ring([14.0, 13.0], 5.0, 1.6, c(0xf5792a));
        d.circle([15.0, 14.0], 2.0, c(0xf5792a));
        let mut x = 28.0;
        for (i, n) in ["File", "Edit", "Render", "Window", "Help"].iter().enumerate() {
            x = self.hmenu(&mut d, x, 5.0, n, i);
        }
        d.line([x + 8.0, 7.0], [x + 8.0, 19.0], 1.0, c(0x333333));
        x += 20.0;
        for (i, n) in TABS.iter().enumerate() {
            let tw = n.len() as f32 * 6.6 + 24.0;
            let r = [x, 5.0, tw, 17.0];
            d.rect(r, 3.0, if self.tab == i { c(0x3b3b3b) } else if self.hov(r) { c(0x2a2a2a) } else { c(0x242424) });
            d.text(x + tw / 2.0, 13.5, n, 10.5, if self.tab == i { c(0xf0f0f0) } else { c(0xbdbdbd) }, 1);
            d.hit(r, Act::Tab(i));
            x += tw + 4.0;
        }
        d.text(x + 8.0, 13.0, "+", 14.0, c(0xcfcfcf), 1);
        d.rect([w - 214.0, 6.0, 100.0, 15.0], 3.0, c(0x2b2b2b));
        d.text(w - 208.0, 13.5, "Scene", 9.5, c(0xd0d0d0), 0);
        d.rect([w - 108.0, 6.0, 100.0, 15.0], 3.0, c(0x2b2b2b));
        d.text(w - 102.0, 13.5, "ViewLayer", 9.5, c(0xd0d0d0), 0);
        // shelf row
        self.shelf_row(&mut d, [4.0, 27.0, w - 8.0, 16.0]);
        // regions
        let top = 48.0;
        let bottom = h - 22.0;
        let tl_h = (h * 0.24).clamp(100.0, 190.0);
        let has_tl = matches!(self.tab, 0 | 4);
        let body_b = if has_tl { bottom - tl_h - 4.0 } else { bottom };
        let (ow, pw) = (240.0_f32.min(w * 0.2), 270.0_f32.min(w * 0.22));
        let mut out_r = [4.0, top, ow, body_b - top];
        let prop_r = [w - 4.0 - pw, top, pw, body_b - top];
        let vx = out_r[0] + ow + 5.0;
        let mut vp_r = [vx, top, prop_r[0] - 5.0 - vx, body_b - top];
        let tl_r = [4.0, body_b + 4.0, w - 8.0, tl_h];
        let mut img_r = [0.0; 4];
        let mut node_r = [0.0; 4];
        match self.tab {
            3 => {
                let sp = top + (body_b - top) * 0.44;
                out_r[3] = sp - 2.5 - top;
                img_r = [out_r[0], sp + 2.5, out_r[2], body_b - sp - 2.5];
                let vb = top + (body_b - top) * 0.46;
                node_r = [vp_r[0], vb + 5.0, vp_r[2], body_b - vb - 5.0];
                vp_r[3] = vb - top;
            }
            4 => {
                img_r = [out_r[0], top, vp_r[0] + vp_r[2] - out_r[0], body_b - top];
                out_r = [0.0; 4];
            }
            _ => {}
        }
        let mut panels: Vec<R4> = vec![prop_r];
        match self.tab {
            4 => panels.extend([img_r, tl_r]),
            3 => panels.extend([out_r, img_r, vp_r, node_r]),
            1 | 2 => panels.extend([out_r, vp_r]),
            _ => panels.extend([out_r, vp_r, tl_r]),
        }
        for r in panels {
            d.rect(r, 5.0, c(0x1d1d1d));
        }
        self.vp = None;
        if self.tab == 4 {
            self.image_editor(&mut d, img_r, true);
        } else {
            self.outliner(&mut d, out_r);
            self.viewport(&mut d, vp_r);
            if self.tab == 3 {
                self.image_editor(&mut d, img_r, false);
                self.node_editor(&mut d, node_r);
            }
        }
        self.props(&mut d, prop_r);
        if has_tl {
            self.timeline(&mut d, tl_r);
        }
        // status bar
        d.rect([0.0, bottom + 3.0, w, h - bottom - 3.0], 0.0, c(0x1b1b1b));
        let hints = match self.tab { 2 => ["Sculpt", "Rotate View", "Options"], 3 => ["Select", "Pan View", "Select"], 4 => ["Sample Color", "Pan View", "Sample Color"], _ => ["Select", "Rotate View", "Options"] };
        let mut hx = 14.0;
        for hn in hints {
            d.frame([hx - 3.0, h - 17.0, 6.0, 10.0], 3.0, 1.0, c(0xaaaaaa));
            d.text(hx + 7.0, h - 11.5, hn, 9.5, c(0xbbbbbb), 0);
            hx += 28.0 + hn.len() as f32 * 5.6;
        }
        let k = self.frame - 1;
        d.text(w - 10.0, h - 11.5, &format!("Time: 00:{:02}+{} (frame {}/250)  |  Memory: -  |  6.0", k / 24, k % 24, self.frame), 9.5, c(0xc4c4c4), 2);
        // overlay layer
        d.li = 1;
        self.overlays(&mut d, w, h);
        d
    }

    fn shelf_row(&mut self, d: &mut Dl, r: R4) {
        d.rect(r, 3.0, c(0x1d1d1d));
        d.rect([r[0] + 5.0, r[1] + 2.0, 12.0, 12.0], 3.0, c(0x2b2b2b));
        d.ring([r[0] + 11.0, r[1] + 8.0], 2.6, 1.0, c(0xdddddd));
        let mut x = r[0] + 24.0;
        for (i, n) in ["General", "View", "Custom"].iter().enumerate() {
            let tw = n.len() as f32 * 5.4 + 18.0;
            let tr = [x, r[1] + 2.0, tw, 12.0];
            let on = self.shelf == i;
            d.rect(tr, 3.0, if on { c(0x3d3d3d) } else if self.hov(tr) { c(0x2c2c2c) } else { c(0x232323) });
            if on {
                d.line([tr[0], tr[1] + 12.0], [tr[0] + tw, tr[1] + 12.0], 1.0, c(0x3d6fe0));
            }
            d.text(x + tw / 2.0, r[1] + 8.5, n, 9.0, if on { c(0xffffff) } else { c(0xaaaaaa) }, 1);
            d.hit(tr, Act::ShelfTab(i));
            x += tw + 2.0;
        }
        x += 10.0;
        d.line([x, r[1] + 3.0], [x, r[1] + 13.0], 1.0, c(0x333333));
        x += 10.0;
        match self.shelf {
            0 => {
                let cols = [0xf2c46a, 0xf0705a, 0x6fd0f0, 0x8cd860, 0xf0a050, 0xc0a0f0];
                for i in 0..6usize {
                    let br = [x + i as f32 * 20.0, r[1] + 1.0, 18.0, 14.0];
                    if self.tool == i {
                        d.rect(br, 3.0, c(0x3a3a3a));
                    } else if self.hov(br) {
                        d.rect(br, 3.0, c(0x2c2c2c));
                    }
                    tool_icon(d, i, [br[0] + 9.0, br[1] + 7.0], if self.tool == i { c(0xffffff) } else { c(cols[i]) });
                    d.hit(br, Act::Tool(i));
                }
            }
            1 => {
                for (k, n) in ["X-Ray", "Overlays", "Gizmo"].iter().enumerate() {
                    let on = [self.view.xray, self.view.overlays, self.view.gizmo][k];
                    x = self.hbtn(d, x, r[1] + 0.0, n, Act::Vtog(k as u8), on);
                }
            }
            _ => d.text(x, r[1] + 8.0, "Empty shelf", 9.0, c(0x777777), 0),
        }
        d.text(r[0] + r[2] - 28.0, r[1] + 8.0, &format!("{}/100", [6, 3, 0][self.shelf.min(2)]), 9.0, c(0x888888), 2);
        d.frame([r[0] + r[2] - 20.0, r[1] + 2.0, 14.0, 12.0], 3.0, 1.0, c(0x555555));
        d.text(r[0] + r[2] - 13.0, r[1] + 8.0, "+", 11.0, c(0xcccccc), 1);
    }

    fn outliner(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, _] = r;
        d.rect([x + 6.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 34.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 64.0, y + 4.0, (w - 140.0).max(30.0), 16.0], 3.0, c(0x2b2b2b));
        d.text(x + 86.0, y + 12.0, "Search...", 9.5, c(0x6d6d6d), 0);
        d.rect([x + w - 52.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + w - 24.0, y + 4.0, 18.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 14.0, y + 29.0, 10.0, 8.0], 1.0, c(0xf0d070));
        d.text(x + 30.0, y + 33.0, "Collection", 11.0, c(0xd6d6d6), 0);
        let rows: Vec<usize> = (0..3).filter(|i| !self.deleted[*i]).collect();
        for (k, i) in rows.into_iter().enumerate() {
            let yy = y + 50.0 + 17.0 * k as f32;
            let row = [x + 2.0, yy - 8.0, w - 4.0, 16.0];
            if self.sel == Some(i) {
                d.rect(row, 2.0, c(0x4a3b2f));
            } else if self.hov(row) {
                d.rect(row, 2.0, c(0x252525));
            }
            d.hit(row, Act::Sel(i));
            let ic = [x + 28.0, yy];
            let oc = c(0xe8a04c);
            match i {
                0 => {
                    d.frame([ic[0] - 3.0, ic[1] - 2.5, 6.0, 5.0], 0.5, 1.2, oc);
                }
                1 => d.frame([ic[0] - 3.0, ic[1] - 3.0, 6.0, 6.0], 0.5, 1.2, oc),
                _ => d.ring(ic, 3.0, 1.2, oc),
            }
            let col = if self.hidden[i] { c(0x6a6a6a) } else if self.sel == Some(i) { c(0xe8a04c) } else { c(0xd6d6d6) };
            d.text(x + 38.0, yy, NAMES[i], 10.5, col, 0);
            let ex = x + w - 22.0;
            let ec = if self.hidden[i] { c(0x5a5a5a) } else { c(0xd0d0d0) };
            d.ring([ex, yy], 3.2, 1.0, ec);
            d.circle([ex, yy], 1.3, ec);
            d.hit([ex - 8.0, yy - 8.0, 16.0, 16.0], Act::Eye(i));
        }
    }

    // ───────────────────────── viewport ─────────────────────────
    fn viewport(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        let (hh, tbw) = (40.0, 40.0);
        d.rect(r, 5.0, c(0x1c1c1c));
        let area = [x + tbw - 6.0, y + hh, w - tbw + 6.0, h - hh];
        self.vp = Some(area);
        if self.view.shading >= 2 {
            d.rect(area, 0.0, if self.view.shading == 3 { c(0x58564a) } else { c(0x4b4a40) });
        }
        d.clip = Some(area);
        self.draw_scene(d, area);
        for s in &self.ann {
            if s.len() > 1 {
                let segs: Vec<[f32; 4]> = s.windows(2).map(|q| [q[0][0], q[0][1], q[1][0], q[1][1]]).collect();
                d.lines(&segs, 1.8, c(0xf5d442));
            }
        }
        if self.view.overlays {
            let pr = self.proj(area);
            let pts: Vec<[f32; 2]> = self.meas.iter().filter_map(|q| pr.pt(*q)).collect();
            for s in &pts {
                d.circle(*s, 3.5, c(0x111111));
                d.circle(*s, 2.6, c(0xffffff));
            }
            if self.meas.len() == 2 && pts.len() == 2 {
                d.dashed(pts[0], pts[1], 1.4, c(0xf5792a), 5.0);
                let dv = sub(self.meas[0], self.meas[1]);
                d.text((pts[0][0] + pts[1][0]) / 2.0, (pts[0][1] + pts[1][1]) / 2.0 - 8.0, &format!("{:.3} m", dot(dv, dv).sqrt()), 10.0, c(0xffffff), 1);
            }
        }
        if self.sculpt_ok() && inr(area, self.mouse) {
            d.ring(self.mouse, self.gv("brush_size", 100.0), 1.0, ca(0xffffff, 0.65));
            d.ring(self.mouse, self.gv("brush_size", 100.0) * 0.5, 0.7, ca(0xffffff, 0.25));
        }
        d.clip = None;
        // text overlay
        let ox = x + tbw + 2.0;
        d.text(ox, y + hh + 12.0, &self.view.name(), 10.0, c(0xe4e4e4), 0);
        let sn = self.sel.map(|i| NAMES[i]).unwrap_or("");
        d.text(ox, y + hh + 24.0, &format!("(1) Collection | {sn}"), 10.0, c(0xe8a04c), 0);
        if self.edit {
            d.text(ox, y + hh + 36.0, &format!("Vertices  {}/8", self.evs.iter().filter(|b| **b).count()), 10.0, c(0xcccccc), 0);
        } else if self.sculpt {
            d.text(ox, y + hh + 36.0, "Vertices  8    Faces  6", 10.0, c(0xcccccc), 0);
        }
        if let Some(m) = &self.modal {
            let nm = match m.mode { 'g' => "Move", 'r' => "Rotate", _ => "Scale" };
            let axs = if m.ax >= 0 { format!("  along {}", ["X", "Y", "Z"][m.ax as usize]) } else { String::new() };
            let vals: V3 = match m.mode { 'g' => self.pos[m.i], 'r' => self.rot.map(|a| a / D2R), _ => self.scl };
            let t = if m.obj { format!("{nm}{axs}    X: {:.3}  Y: {:.3}  Z: {:.3}", vals[0], vals[1], vals[2]) } else { format!("{nm}{axs}    {} vertices", m.sel.len()) };
            d.text(area[0] + 12.0, area[1] + area[3] - 22.0, &t, 10.0, c(0xe4e4e4), 0);
            d.text(area[0] + 12.0, area[1] + area[3] - 10.0, "X / Y / Z constrain axis · Click or Enter confirm · Esc cancel", 9.0, c(0x9a9a9a), 0);
        }
        // gizmo + view buttons
        if self.gizmo_on(area) {
            let g = self.gizmo_center(area);
            if self.hov([g[0] - 32.0, g[1] - 32.0, 64.0, 64.0]) {
                d.circle(g, 32.0, ca(0xffffff, 0.07));
            }
            for a in self.gizmo_axes(area) {
                let col = c(a.col);
                if a.pos {
                    d.line(g, [a.x, a.y], 1.4, col);
                    d.circle([a.x, a.y], 5.8, col);
                    d.text(a.x, a.y, a.l, 7.5, c(0x161616), 1);
                } else {
                    d.circle([a.x, a.y], 4.3, Hsla { a: 0.4, ..col });
                    d.ring([a.x, a.y], 4.3, 1.0, Hsla { a: 0.8, ..col });
                }
            }
            for j in 0..4u8 {
                let b = [area[0] + area[2] - 16.0, g[1] + 42.0 + j as f32 * 20.0];
                let on = (j == 2 && self.view.cam) || (j == 3 && self.view.ortho);
                d.circle(b, 9.0, if on { c(0x3d6fe0) } else { c(0x2b2b2b) });
                d.ring(b, 9.0, 0.8, c(0x3d3d3d));
                let st = c(0xdddddd);
                match j {
                    0 => {
                        d.ring([b[0] - 1.0, b[1] - 1.0], 3.2, 1.2, st);
                        d.line([b[0] + 1.5, b[1] + 1.5], [b[0] + 4.0, b[1] + 4.0], 1.2, st);
                    }
                    1 => d.lines(&[[b[0] - 4.0, b[1], b[0] + 4.0, b[1]], [b[0], b[1] - 4.0, b[0], b[1] + 4.0]], 1.2, st),
                    2 => {
                        d.frame([b[0] - 4.0, b[1] - 2.5, 6.0, 5.0], 0.5, 1.2, st);
                        d.tri([b[0] + 3.5, b[1]], 2.0, -1.0, st);
                    }
                    _ => {
                        d.frame([b[0] - 3.5, b[1] - 3.5, 7.0, 7.0], 0.0, 1.2, st);
                        d.lines(&[[b[0], b[1] - 3.5, b[0], b[1] + 3.5], [b[0] - 3.5, b[1], b[0] + 3.5, b[1]]], 0.8, st);
                    }
                }
                d.hit([b[0] - 9.0, b[1] - 9.0, 18.0, 18.0], Act::VB(j));
            }
        }
        // left toolbar
        if self.sculpt {
            d.rect([x + 8.0, y + hh + 8.0, 26.0, 11.0 * 24.0], 3.0, c(0x222222));
            for i in 0..11usize {
                let br = [x + 8.0, y + hh + 8.0 + i as f32 * 24.0, 26.0, 23.0];
                if self.brush == i {
                    d.rect(br, 3.0, c(0x3d6fe0));
                } else if self.hov(br) {
                    d.rect(br, 3.0, c(0x2c2c2c));
                }
                d.text(br[0] + 13.0, br[1] + 11.5, BAB[i], 9.5, if self.brush == i { c(0xffffff) } else { c(0xcccccc) }, 1);
                d.hit(br, Act::Brush(i));
            }
        } else {
            d.rect([x + 8.0, y + hh + 8.0, 26.0, 9.0 * 29.0], 3.0, c(0x222222));
            let cols = [0xf2c46a, 0xf0705a, 0x6fd0f0, 0x8cd860, 0xf0a050, 0xc0a0f0, 0xf5d442, 0x7fd4ee, 0xe8a04c];
            for i in 0..9usize {
                let br = [x + 8.0, y + hh + 8.0 + i as f32 * 29.0, 26.0, 27.0];
                if self.tool == i {
                    d.rect(br, 3.0, c(0x3a3a3a));
                } else if self.hov(br) {
                    d.rect(br, 3.0, c(0x2c2c2c));
                }
                tool_icon(d, i, [br[0] + 13.0, br[1] + 13.5], if self.tool == i { c(0xffffff) } else { c(cols[i]) });
                d.hit(br, Act::Tool(i));
            }
        }
        // header
        d.rect([x, y, w, hh], 5.0, c(0x1d1d1d));
        let mut hx = x + 6.0;
        d.rect([hx, y + 4.0, 26.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([hx + 5.0, y + 9.0, 9.0, 6.0], 0.5, c(0xf5a54a));
        d.chevron([hx + 20.0, y + 12.0]);
        hx += 30.0;
        let mode = if self.edit { "Edit Mode" } else if self.sculpt { "Sculpt Mode" } else { "Object Mode" };
        let mw = mode.len() as f32 * 6.2 + 22.0;
        d.rect([hx, y + 4.0, mw, 16.0], 3.0, if self.menu.map(|m| m.0) == Some(10) { c(0x3d6fe0) } else { c(0x2b2b2b) });
        d.text(hx + 8.0, y + 12.0, mode, 10.0, c(0xdddddd), 0);
        d.chevron([hx + mw - 8.0, y + 12.0]);
        d.hit([hx, y + 4.0, mw, 16.0], Act::Menu(10, hx, y + 22.0));
        hx += mw + 6.0;
        for (id, n) in [(11, "View"), (12, "Select"), (13, "Add"), (14, "Object")] {
            if hx > x + w - 260.0 {
                break;
            }
            hx = self.hmenu(d, hx, y + 4.0, n, id);
        }
        if w > 560.0 {
            hx += 6.0;
            hx = self.hbtn(d, hx, y + 4.0, if self.snap { "Snap On" } else { "Snap Off" }, Act::Cmd(Cmd::Snap), self.snap);
            let _ = self.hbtn(d, hx, y + 4.0, "Global", Act::Noop, false);
        }
        // right: shading group + toggles
        let rx = x + w - 8.0;
        let sx = rx - 4.0 * 16.0;
        d.rect([sx, y + 4.0, 64.0, 16.0], 3.0, c(0x2b2b2b));
        for i in 0..4usize {
            let br = [sx + i as f32 * 16.0, y + 4.0, 16.0, 16.0];
            let on = self.view.shading == i;
            if on {
                d.rect(br, 3.0, c(0x3d6fe0));
            }
            let col = if on { c(0xffffff) } else { c(0xcccccc) };
            let m = [br[0] + 8.0, br[1] + 8.0];
            match i {
                0 => {
                    d.ring(m, 4.0, 1.0, col);
                    d.line([m[0] - 4.0, m[1]], [m[0] + 4.0, m[1]], 0.8, col);
                }
                1 => d.circle(m, 4.0, col),
                2 => {
                    d.ring(m, 4.0, 1.0, col);
                    d.circle([m[0] - 1.0, m[1]], 2.0, col);
                }
                _ => {
                    d.ring(m, 4.0, 1.0, col);
                    d.circle([m[0] - 1.2, m[1] - 1.2], 1.4, col);
                }
            }
            d.hit(br, Act::Shade(i));
        }
        let mut tx = sx - 4.0;
        for (k, on) in [(2u8, self.view.gizmo), (1, self.view.overlays), (0, self.view.xray)] {
            let br = [tx - 17.0, y + 4.0, 17.0, 16.0];
            d.rect(br, 3.0, if on { c(0x3d6fe0) } else if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            let col = if on { c(0xffffff) } else { c(0xbbbbbb) };
            let m = [br[0] + 8.5, br[1] + 8.0];
            match k {
                0 => {
                    d.frame([m[0] - 3.5, m[1] - 3.5, 5.0, 5.0], 0.0, 1.0, col);
                    d.frame([m[0] - 1.5, m[1] - 1.5, 5.0, 5.0], 0.0, 1.0, col);
                }
                1 => {
                    d.ring([m[0] - 1.5, m[1]], 3.0, 1.0, col);
                    d.ring([m[0] + 1.5, m[1]], 3.0, 1.0, col);
                }
                _ => {
                    d.line([m[0] - 3.0, m[1] + 3.0], [m[0] + 3.0, m[1] - 3.0], 1.2, col);
                    d.tri([m[0] + 3.0, m[1] - 3.0], 1.8, 1.0, col);
                }
            }
            d.hit(br, Act::Vtog(k));
            tx -= 20.0;
        }
        // second header row
        let y2 = y + 22.0;
        if self.sculpt {
            let mut bx = x + 6.0;
            let nm = BRUSHES[self.brush.min(10)];
            let bw = nm.len() as f32 * 6.2 + 26.0;
            d.rect([bx, y2, bw, 16.0], 3.0, c(0x2b2b2b));
            d.text(bx + 8.0, y2 + 8.0, nm, 10.0, c(0xdddddd), 0);
            d.chevron([bx + bw - 8.0, y2 + 8.0]);
            bx += bw + 4.0;
            for (k, name, key, def, lo, hi, dec) in [(0, "Size", "brush_size", 100.0, 5.0, 250.0, 0u8), (1, "Strength", "brush_str", 0.5, 0.0, 1.0, 3u8)] {
                let _ = k;
                if bx + 130.0 > x + w - 6.0 {
                    break;
                }
                let sr = [bx, y2, 124.0, 16.0];
                let v = self.gv(key, def);
                d.rect(sr, 3.0, c(0x2b2b2b));
                d.rect([sr[0], sr[1], sr[2] * ((v - lo) / (hi - lo)).clamp(0.0, 1.0), 16.0], 3.0, c(0x3d6fe0));
                d.text(sr[0] + 6.0, y2 + 8.0, name, 9.5, c(0xdddddd), 0);
                d.text(sr[0] + sr[2] - 6.0, y2 + 8.0, &format!("{:.*}", dec as usize, v), 9.5, c(0xdddddd), 2);
                d.hit(sr, Act::Slide(key, lo, hi, dec, sr[0], sr[2]));
                bx += 128.0;
            }
        } else if w > 200.0 {
            let g = [x + 6.0, y2, 82.0, 16.0];
            d.rect(g, 3.0, c(0x2b2b2b));
            d.rect([g[0] + 1.0, g[1], 16.0, 16.0], 3.0, c(0x3d6fe0));
            for k in 0..5usize {
                let m = [g[0] + 9.0 + k as f32 * 16.0, g[1] + 8.0];
                let col = if k == 0 { c(0xffffff) } else { c(0xe8a04c) };
                d.frame([m[0] - 3.0, m[1] - 3.0, 6.0, 6.0], 0.0, 1.0, col);
                if k == 0 || k == 1 {
                    d.rect([m[0] - 1.5, m[1] - 1.5, 3.0, 3.0], 0.0, col);
                }
            }
        }
    }

    // ───────────────────────── properties ─────────────────────────
    fn p_sec(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, k: &'static str, def: bool) -> bool {
        let open = self.sec.get(k).copied().unwrap_or(def);
        let r = [x, *y, w, 18.0];
        d.rect(r, 3.0, if self.hov(r) { c(0x2d2d2d) } else { c(0x262626) });
        let ac = c(0x999999);
        if open {
            d.lines(&[[x + 5.0, *y + 8.0, x + 8.0, *y + 11.0], [x + 8.0, *y + 11.0, x + 11.0, *y + 8.0]], 1.0, ac);
        } else {
            d.lines(&[[x + 7.0, *y + 6.0, x + 10.0, *y + 9.0], [x + 10.0, *y + 9.0, x + 7.0, *y + 12.0]], 1.0, ac);
        }
        d.text(x + 18.0, *y + 9.0, k, 10.5, c(0xcfcfcf), 0);
        d.hit(r, Act::Sec(k));
        *y += 22.0;
        open
    }
    #[allow(clippy::too_many_arguments)]
    fn p_slider(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, def: f32, lo: f32, hi: f32, dec: u8, suf: &str) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let fr = [x + lw, *y, w - lw, 16.0];
        let v = self.gv(key, def);
        let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        d.text(x + lw - 6.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 2);
        d.rect(fr, 3.0, c(0x2b2b2b));
        if f > 0.0 {
            d.rect([fr[0], fr[1], fr[2] * f, 16.0], 3.0, c(0x3d6fe0));
        }
        d.text(fr[0] + fr[2] / 2.0, *y + 8.0, &format!("{:.*}{}", dec as usize, v, suf), 9.5, c(0xffffff), 1);
        d.hit(fr, Act::Slide(key, lo, hi, dec, fr[0], fr[2]));
        *y += 20.0;
    }
    fn p_check(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, def: bool) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let on = self.gv(key, if def { 1.0 } else { 0.0 }) > 0.5;
        let bx = [x + lw, *y + 3.0, 10.0, 10.0];
        d.rect(bx, 2.0, if on { c(0x3d6fe0) } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(bx[0] + 16.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 0);
        d.hit([x, *y, w, 16.0], Act::Toggle(key));
        *y += 20.0;
    }
    fn p_seg(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, opts: &[&str]) {
        d.text(x, *y + 6.0, name, 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let n = opts.len() as f32;
        let bw = (w - (n - 1.0) * 3.0) / n;
        let sel = self.gv(key, 0.0) as usize;
        for (i, o) in opts.iter().enumerate() {
            let br = [x + i as f32 * (bw + 3.0), *y, bw, 17.0];
            d.rect(br, 3.0, if sel == i { c(0x3d6fe0) } else if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            d.text(br[0] + bw / 2.0, *y + 8.5, o, 9.0, if sel == i { c(0xffffff) } else { c(0xdddddd) }, 1);
            d.hit(br, Act::Set(key, i));
        }
        *y += 23.0;
    }
    fn p_drop(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, opts: &'static [&'static str]) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let fr = [x + lw, *y, w - lw, 16.0];
        let sel = (self.gv(key, 0.0) as usize).min(opts.len() - 1);
        d.text(x + lw - 6.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 2);
        d.rect(fr, 3.0, if self.hov(fr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(fr[0] + 6.0, *y + 8.0, opts[sel], 9.5, c(0xdddddd), 0);
        d.chevron([fr[0] + fr[2] - 8.0, *y + 8.0]);
        d.hit(fr, Act::Dd(key, opts, fr));
        *y += 20.0;
    }
    fn p_xyz(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, title: &str, kind: u8) {
        d.text(x, *y + 6.0, title, 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let bw = (w - 6.0) / 3.0;
        for ax in 0..3u8 {
            let br = [x + ax as f32 * (bw + 3.0), *y, bw, 16.0];
            d.rect(br, 3.0, if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            let suf = match kind { 0 => " m", 1 => "°", _ => "" };
            d.text(br[0] + 6.0, *y + 8.0, ["X", "Y", "Z"][ax as usize], 9.0, c(0x9a9a9a), 0);
            d.text(br[0] + bw - 5.0, *y + 8.0, &format!("{:.3}{}", self.num_get(kind, ax as usize), suf), 9.0, c(0xffffff), 2);
            d.hit(br, Act::Num(kind, ax));
        }
        *y += 22.0;
    }
    fn num_get(&self, kind: u8, ax: usize) -> f32 {
        let s = self.sel.unwrap_or(1);
        match kind {
            0 => self.pos[s][ax],
            1 => self.rot[ax] / D2R,
            _ => self.scl[ax],
        }
    }
    fn num_set(&mut self, kind: u8, ax: usize, v: f32) {
        let s = self.sel.unwrap_or(1);
        match kind {
            0 => self.pos[s][ax] = v,
            1 => self.rot[ax] = v * D2R,
            _ => self.scl[ax] = v.clamp(0.01, 100.0),
        }
    }

    fn props(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        d.rect([x + 5.0, y + 4.0, 26.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + w - 120.0, y + 4.0, 100.0, 16.0], 3.0, c(0x2b2b2b));
        d.text(x + w - 98.0, y + 12.0, "Search...", 9.5, c(0x6d6d6d), 0);
        d.rect([x + 1.0, y + 22.0, 20.0, (8.0_f32 * 24.0 + 6.0).min(h - 24.0)], 3.0, c(0x212121));
        let tc = [0x9ab4ee, 0xc08af0, 0xc08af0, 0x6fa8f5, 0xe56a6a, 0xe56a6a, 0xe8a04c, 0xe56a6a];
        for i in 0..8usize {
            let br = [x + 3.0, y + 26.0 + i as f32 * 24.0, 16.0, 20.0];
            if br[1] + br[3] > y + h {
                break;
            }
            if self.prop_tab == i {
                d.rect(br, 3.0, c(0x3a3a3a));
            } else if self.hov(br) {
                d.rect(br, 3.0, c(0x2c2c2c));
            }
            let m = [br[0] + 8.0, br[1] + 10.0];
            let col = if self.prop_tab == i { c(0xffffff) } else { c(tc[i]) };
            match i {
                0 => d.line([m[0] - 3.0, m[1] + 3.0], [m[0] + 3.0, m[1] - 3.0], 1.5, col),
                1 | 2 => d.frame([m[0] - 4.0, m[1] - 3.0, 8.0, 6.0], 1.0, 1.2, col),
                3 => d.frame([m[0] - 4.0, m[1] - 4.0, 8.0, 8.0], 0.0, 1.2, col),
                4 | 5 => d.ring(m, 3.8, 1.2, col),
                6 => {
                    d.frame([m[0] - 3.5, m[1] - 3.5, 7.0, 7.0], 0.0, 1.2, col);
                    d.rect([m[0] - 1.5, m[1] - 1.5, 3.0, 3.0], 0.0, col);
                }
                _ => {
                    d.circle(m, 4.0, Hsla { a: 0.6, ..col });
                    d.ring(m, 4.0, 1.2, col);
                }
            }
            d.hit(br, Act::PTab(i));
        }
        let title = if self.prop_tab == 6 { self.sel.map(|i| NAMES[i]).unwrap_or("Object") } else { ["Brush", "Scene", "Output", "View Layer", "Scene", "World", "Object", "Material"][self.prop_tab] };
        d.text(x + 34.0, y + 34.0, title, 12.0, c(0xd8d8d8), 0);
        let (cx, cw) = (x + 28.0, w - 38.0);
        let mut yy = y + 48.0;
        let (y, _) = (&mut yy, h);
        match self.prop_tab {
            0 => {
                self.p_slider(d, cx, cw, y, "Size", "brush_size", 100.0, 5.0, 250.0, 0, " px");
                self.p_slider(d, cx, cw, y, "Strength", "brush_str", 0.5, 0.0, 1.0, 3, "");
                self.p_seg(d, cx, cw, y, "Direction", "dir", &["Add", "Subtract"]);
                self.p_check(d, cx, cw, y, "Proportional Editing", "prop_on", false);
                self.p_slider(d, cx, cw, y, "Falloff Radius", "prop_r", 1.5, 0.2, 4.0, 2, "");
                d.text(cx, *y + 8.0, if self.sculpt { "Sculpt Mode active" } else { "Enter Sculpt Mode to use brushes" }, 9.5, c(0x777777), 0);
            }
            1 | 4 => {
                self.p_seg(d, cx, cw, y, "Render Engine", "engine", ENGINES);
                if self.p_sec(d, cx, cw, y, "Sampling", true) {
                    self.p_drop(d, cx, cw, y, "Denoiser", "denoiser", DENOISERS);
                    self.p_slider(d, cx, cw, y, "Viewport", "vp_samples", 16.0, 1.0, 64.0, 0, "");
                    self.p_slider(d, cx, cw, y, "Render", "r_samples", 64.0, 1.0, 256.0, 0, "");
                    self.p_check(d, cx, cw, y, "Denoise", "denoise", true);
                }
                if self.p_sec(d, cx, cw, y, "Raytracing", false) {
                    self.p_drop(d, cx, cw, y, "Method", "rtm", METHODS);
                    self.p_check(d, cx, cw, y, "Fast GI", "fgi", false);
                    self.p_slider(d, cx, cw, y, "Resolution", "rtr", 0.5, 0.0, 1.0, 2, "");
                }
                if self.p_sec(d, cx, cw, y, "Shadows", false) {
                    self.p_check(d, cx, cw, y, "Soft Shadows", "soft", true);
                    self.p_slider(d, cx, cw, y, "Rays", "rays", 2.0, 1.0, 10.0, 0, "");
                }
                if self.p_sec(d, cx, cw, y, "Film", false) {
                    self.p_drop(d, cx, cw, y, "Filter", "flt", FILTERS);
                    self.p_check(d, cx, cw, y, "Transparent", "transp", false);
                    self.p_slider(d, cx, cw, y, "Filter Size", "fsz", 1.5, 0.0, 5.0, 2, " px");
                }
                if self.p_sec(d, cx, cw, y, "Color Management", false) {
                    self.p_drop(d, cx, cw, y, "Transform", "vt", VTRANS);
                    self.p_drop(d, cx, cw, y, "Look", "look", LOOKS);
                    self.p_slider(d, cx, cw, y, "Exposure", "exposure", 0.0, -10.0, 10.0, 3, "");
                }
                if self.p_sec(d, cx, cw, y, "Motion Blur", false) {
                    self.p_slider(d, cx, cw, y, "Shutter", "shut", 0.5, 0.0, 1.0, 2, "");
                }
                if self.p_sec(d, cx, cw, y, "Simplify", false) {
                    self.p_slider(d, cx, cw, y, "Max Subdiv", "msub", 6.0, 0.0, 10.0, 0, "");
                }
            }
            2 => {
                if self.p_sec(d, cx, cw, y, "Format", true) {
                    self.p_slider(d, cx, cw, y, "Resolution X", "res_x", 1920.0, 4.0, 4096.0, 0, " px");
                    self.p_slider(d, cx, cw, y, "Resolution Y", "res_y", 1080.0, 4.0, 4096.0, 0, " px");
                    self.p_slider(d, cx, cw, y, "Scale", "res_pct", 100.0, 1.0, 200.0, 0, "%");
                    self.p_slider(d, cx, cw, y, "Frame Rate", "fps", 24.0, 1.0, 120.0, 0, " fps");
                }
                if self.p_sec(d, cx, cw, y, "Output", true) {
                    self.p_drop(d, cx, cw, y, "File Format", "fmt", FORMATS);
                }
            }
            3 => {
                if self.p_sec(d, cx, cw, y, "Passes", true) {
                    self.p_check(d, cx, cw, y, "Combined", "p_comb", true);
                    self.p_check(d, cx, cw, y, "Z", "p_z", false);
                    self.p_check(d, cx, cw, y, "Mist", "p_mist", false);
                    self.p_check(d, cx, cw, y, "Normal", "p_norm", false);
                }
            }
            5 => {
                if self.p_sec(d, cx, cw, y, "Surface", true) {
                    self.p_slider(d, cx, cw, y, "Red", "wr", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Green", "wg", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Blue", "wb", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Strength", "wstr", 1.0, 0.0, 10.0, 2, "");
                }
            }
            6 => {
                if self.sel.is_none() {
                    d.text(cx, *y + 8.0, "No active object", 10.0, c(0x777777), 0);
                } else if self.p_sec(d, cx, cw, y, "Transform", true) {
                    self.p_xyz(d, cx, cw, y, "Location", 0);
                    if self.sel == Some(1) {
                        self.p_xyz(d, cx, cw, y, "Rotation", 1);
                        self.p_xyz(d, cx, cw, y, "Scale", 2);
                    }
                }
            }
            7 => {
                if self.p_sec(d, cx, cw, y, "Surface", true) {
                    d.text(cx, *y + 6.0, "Principled BSDF", 10.0, c(0xd0d0d0), 0);
                    *y += 16.0;
                    self.p_slider(d, cx, cw, y, "Base R", "mr", 1.0, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Base G", "mg", 0.62, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Base B", "mb", 0.4, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Metallic", "met", 0.0, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Roughness", "rough", 0.5, 0.0, 1.0, 2, "");
                }
            }
            _ => {}
        }
    }

    // ───────────────────────── timeline ─────────────────────────
    fn timeline(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        let hy = y + 10.0;
        d.rect([x + 7.0, y + 3.0, 26.0, 14.0], 3.0, c(0x2b2b2b));
        d.ring([x + 18.0, hy], 4.0, 1.1, c(0x8fd6a0));
        d.rect([x + 36.0, y + 3.0, 62.0, 14.0], 3.0, c(0x2b2b2b));
        d.text(x + 44.0, hy, "Playback", 9.5, c(0xdddddd), 0);
        d.text(x + 112.0, hy, "View", 10.0, c(0xdddddd), 0);
        d.text(x + 152.0, hy, "Marker", 10.0, c(0xdddddd), 0);
        let bx = (x + w * 0.45).max(x + 200.0).min((x + w - 200.0).max(x + 200.0));
        d.rect([bx, y + 3.0, 152.0, 14.0], 0.0, c(0x2b2b2b));
        if self.playing != 0 {
            d.rect([bx + if self.playing > 0 { 76.0 } else { 57.0 }, y + 3.0, 19.0, 14.0], 2.0, c(0x3d6fe0));
        }
        for i in 0..8u8 {
            let m = [bx + 9.5 + i as f32 * 19.0, hy];
            let col = c(0xe0e0e0);
            match i {
                0 => {
                    d.tri(m, 3.2, -1.0, col);
                    d.line([m[0] - 4.0, m[1] - 3.0], [m[0] - 4.0, m[1] + 3.0], 1.0, col);
                }
                1 | 2 | 3 => d.tri(m, 3.4, -1.0, col),
                4 | 5 | 6 => d.tri(m, 3.4, 1.0, col),
                _ => {
                    d.tri(m, 3.2, 1.0, col);
                    d.line([m[0] + 4.0, m[1] - 3.0], [m[0] + 4.0, m[1] + 3.0], 1.0, col);
                }
            }
            d.hit([bx + i as f32 * 19.0, y + 3.0, 19.0, 14.0], Act::Tr(i));
        }
        let kr = [bx + 160.0, y + 3.0, 30.0, 14.0];
        d.rect(kr, 3.0, if self.hov(kr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        let kc = [kr[0] + 15.0, kr[1] + 7.0];
        d.poly(&[[kc[0], kc[1] - 4.5], [kc[0] + 4.5, kc[1]], [kc[0], kc[1] + 4.5], [kc[0] - 4.5, kc[1]]], c(0xe8b84c));
        d.hit(kr, Act::Key);
        if w > 520.0 {
            for (fx, fw, t) in [(x + w - 190.0, 40.0, self.frame.to_string()), (x + w - 146.0, 64.0, "Start: 1".to_string()), (x + w - 78.0, 70.0, "End: 250".to_string())] {
                d.rect([fx, y + 3.0, fw, 14.0], 3.0, c(0x2b2b2b));
                d.text(fx + fw / 2.0, hy, &t, 9.5, c(0xdddddd), 1);
            }
        }
        let cw = if w >= 260.0 { (w * 0.22).min(120.0) } else { 0.0 };
        let top = y + 22.0;
        let (tr, tw) = (x + cw, w - cw);
        let ppf = tw / 356.0;
        let xf = |f: f32| tr + (f + 18.5) * ppf;
        if cw > 0.0 {
            d.rect([x + 1.0, top, cw, h - 22.0], 0.0, c(0x1a1a1a));
            d.rect([x + 8.0, top + 3.0, cw - 16.0, 14.0], 3.0, c(0x2b2b2b));
            d.text(x + 22.0, top + 10.0, "Search...", 9.0, c(0x6d6d6d), 0);
            d.text(x + 16.0, top + 28.0, "> Summary", 10.0, c(0xcfcfcf), 0);
        }
        d.rect([tr, top, tw, 16.0], 0.0, c(0x202020));
        d.rect([tr, top + 16.0, tw, h - 38.0], 0.0, c(0x171717));
        d.rect([xf(1.0), top + 16.0, 249.0 * ppf, h - 38.0], 0.0, c(0x262626));
        let step = [12.0, 24.0, 48.0, 96.0, 192.0].into_iter().find(|q| q * ppf >= 28.0).unwrap_or(192.0);
        let mut f = -12.0_f32;
        while f <= 336.0 {
            let fx = xf(f);
            if f != 0.0 && fx > tr + 8.0 && fx < tr + tw - 8.0 {
                d.line([fx, top + 16.0], [fx, y + h], 0.6, c(0x2f2f2f));
                d.text(fx, top + 8.0, &format!("{}", f as i32), 9.5, c(0x9c9c9c), 1);
            }
            f += step;
        }
        let mut kfs: Vec<i32> = self.kf.iter().flat_map(|m| m.keys().copied()).collect();
        kfs.sort();
        kfs.dedup();
        for kfr in kfs {
            let kc = [xf(kfr as f32), top + 28.0];
            let on = self.sel.is_some_and(|s| self.kf[s].contains_key(&kfr));
            d.poly(&[[kc[0], kc[1] - 4.0], [kc[0] + 4.0, kc[1]], [kc[0], kc[1] + 4.0], [kc[0] - 4.0, kc[1]]], if on { c(0xf5c542) } else { c(0xc9a13a) });
        }
        d.hit([tr, top, tw, h - 22.0], Act::Scrub(tr, ppf));
        let px_ = xf(self.frame as f32);
        d.line([px_, top + 16.0], [px_, y + h], 1.0, c(0x3d6fe0));
        d.rect([px_ - 9.0, top + 1.0, 18.0, 14.0], 2.0, c(0x3d6fe0));
        d.text(px_, top + 8.0, &self.frame.to_string(), 9.5, c(0xffffff), 1);
    }

    // ───────────────────────── image / node editors ─────────────────────────
    fn image_editor(&mut self, d: &mut Dl, r: R4, render: bool) {
        d.text(r[0] + 12.0, r[1] + 11.0, "View", 10.0, c(0xdddddd), 0);
        d.text(r[0] + 50.0, r[1] + 11.0, "Image", 10.0, c(0xdddddd), 0);
        d.text(r[0] + 100.0, r[1] + 11.0, if render { "Render Result" } else { "Image" }, 10.0, c(0xf0f0f0), 0);
        if render {
            let br = [r[0] + r[2] - 84.0, r[1] + 3.0, 76.0, 16.0];
            d.rect(br, 3.0, if self.hov(br) { c(0x3d6fe0) } else { c(0x2b2b2b) });
            d.text(br[0] + 38.0, br[1] + 8.0, "Render F12", 9.5, c(0xeeeeee), 1);
            d.hit(br, Act::Cmd(Cmd::Render));
        }
        let body = [r[0] + 2.0, r[1] + 22.0, r[2] - 4.0, r[3] - 24.0];
        if body[2] < 30.0 || body[3] < 30.0 {
            return;
        }
        d.rect(body, 0.0, c(0x151515));
        let asp = (self.gv("res_x", 1920.0) / self.gv("res_y", 1080.0).max(1.0)).clamp(0.2, 5.0);
        let a = (body[2] - 16.0).max(10.0).min((body[3] - 16.0).max(10.0) * asp);
        let fr = [body[0] + (body[2] - a) / 2.0, body[1] + (body[3] - a / asp) / 2.0, a, a / asp];
        let cs = 12.0_f32;
        for iy in 0..(fr[3] / cs).ceil() as i32 {
            for ix in 0..(fr[2] / cs).ceil() as i32 {
                let cell = [fr[0] + ix as f32 * cs, fr[1] + iy as f32 * cs, cs.min(fr[0] + fr[2] - (fr[0] + ix as f32 * cs)), cs.min(fr[1] + fr[3] - (fr[1] + iy as f32 * cs))];
                d.rect(cell, 0.0, if (ix + iy) % 2 == 0 { c(0x2e2e2e) } else { c(0x252525) });
            }
        }
        if render && self.rendered {
            let ws = self.gv("wstr", 1.0);
            let wc = [self.gv("wr", 0.05), self.gv("wg", 0.05), self.gv("wb", 0.05)].map(|x| (x.max(0.0).powf(1.0 / 2.2) * 255.0 * ws).clamp(0.0, 255.0));
            d.rect(fr, 0.0, cf(wc[0], wc[1], wc[2]));
            d.clip = Some(fr);
            let (y, pi, dd) = self.cam_orient();
            let pr = Proj { e: self.pos[0], b: basis(y, pi), fp: fr[2] / 0.72, cx: fr[0] + fr[2] / 2.0, cy: fr[1] + fr[3] / 2.0, ortho: false, dist: dd };
            if let Some(poly) = pr.poly(&[[-9., -9., 0.], [9., -9., 0.], [9., 9., 0.], [-9., 9., 0.]]) {
                d.poly(&poly, c(0x3a3a3a));
            }
            if self.visible(1) {
                let verts: Vec<V3> = self.cv.iter().map(|q| self.cube_t(*q)).collect();
                let wn = self.world_normals(&verts);
                let mut faces: Vec<(usize, f32)> = vec![];
                for (i, f) in CF.iter().enumerate() {
                    let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 0.25);
                    if dot(wn[i], sub(pr.e, cen)) > 0.0 {
                        faces.push((i, f.iter().map(|k| pr.q(verts[*k])[2]).sum::<f32>()));
                    }
                }
                faces.sort_by(|a, b| b.1.total_cmp(&a.1));
                let mc = [self.gv("mr", 1.0), self.gv("mg", 0.62), self.gv("mb", 0.4)];
                let (met, rough) = (self.gv("met", 0.0), self.gv("rough", 0.5));
                for (i, _) in faces {
                    let n = wn[i];
                    let sh = dot([dot(n, pr.b.r), dot(n, pr.b.u), -dot(n, pr.b.f)], LV).max(0.0);
                    let g = 120.0 + 100.0 * sh;
                    let dk = 1.0 - 0.5 * met;
                    let spc = (1.0 - rough) * 40.0 * sh.powi(8);
                    let pts: Vec<V3> = CF[i].iter().map(|k| verts[*k]).collect();
                    if let Some(poly) = pr.poly(&pts) {
                        d.poly(&poly, cf(g * mc[0] * dk + spc, g * mc[1] * dk + spc, g * mc[2] * dk + spc));
                    }
                }
            }
            d.clip = None;
        } else if render {
            d.text(fr[0] + fr[2] / 2.0, fr[1] + fr[3] / 2.0, "Press F12 to render", 11.0, c(0x888888), 1);
        }
        d.frame(fr, 0.0, 0.8, c(0x555555));
    }

    fn node_editor(&self, d: &mut Dl, r: R4) {
        for (i, n) in ["Object", "View", "Select", "Add", "Node", "Slot 1", "Material"].iter().enumerate() {
            d.text(r[0] + 10.0 + i as f32 * 48.0, r[1] + 11.0, n, 10.0, c(0xdddddd), 0);
        }
        let body = [r[0] + 2.0, r[1] + 22.0, r[2] - 4.0, r[3] - 40.0];
        if body[2] < 60.0 || body[3] < 60.0 {
            return;
        }
        d.rect(body, 0.0, c(0x1a1a1a));
        d.clip = Some(body);
        let mut gx = body[0] + 6.0;
        while gx < body[0] + body[2] {
            let mut gy = body[1] + 6.0;
            while gy < body[1] + body[3] {
                d.rect([gx, gy, 1.2, 1.2], 0.0, c(0x2c2c2c));
                gy += 16.0;
            }
            gx += 16.0;
        }
        let g = c(0x63c76a);
        let gray = c(0x9a9a9a);
        let node = |d: &mut Dl, x: f32, y: f32, w: f32, title: &str, hc: u32, rows: &[(&str, &str, Hsla, bool)]| -> Vec<[f32; 2]> {
            let h = 16.0 + rows.len() as f32 * 14.0;
            d.rect([x, y, w, h], 4.0, c(0x2b2b2b));
            d.rect([x, y, w, 16.0], 4.0, c(hc));
            d.frame([x, y, w, h], 4.0, 0.8, c(0x111111));
            d.text(x + 8.0, y + 8.0, title, 9.5, c(0xffffff), 0);
            let mut out = vec![];
            for (i, (n, v, col, is_out)) in rows.iter().enumerate() {
                let yy = y + 16.0 + i as f32 * 14.0 + 7.0;
                let sx = if *is_out { x + w } else { x };
                d.circle([sx, yy], 3.2, *col);
                if v.is_empty() {
                    d.text(if *is_out { x + w - 9.0 } else { x + 9.0 }, yy, n, 9.0, c(0xd0d0d0), if *is_out { 2 } else { 0 });
                } else {
                    d.rect([x + 6.0, yy - 5.5, w - 12.0, 11.0], 3.0, c(0x4a4a4a));
                    d.text(x + 10.0, yy, n, 9.0, c(0xdddddd), 0);
                    d.text(x + w - 10.0, yy, v, 9.0, c(0xffffff), 2);
                }
                out.push([sx, yy]);
            }
            out
        };
        let (bx, by) = (body[0] + 40.0, body[1] + 20.0);
        let mcol = cf(self.gv("mr", 1.0) * 255.0, self.gv("mg", 0.62) * 255.0, self.gv("mb", 0.4) * 255.0);
        let met = format!("{:.3}", self.gv("met", 0.0));
        let rou = format!("{:.3}", self.gv("rough", 0.5));
        let sa = node(d, bx, by, 150.0, "Principled BSDF", 0x2e6b3a, &[("BSDF", "", g, true), ("Base Color", "", mcol, false), ("Metallic", &met, gray, false), ("Roughness", &rou, gray, false), ("IOR", "1.500", gray, false), ("Alpha", "1.000", gray, false), ("Normal", "", c(0x7a7ae0), false)]);
        let so = node(d, bx + 250.0, by, 110.0, "Material Output", 0x8b2a2a, &[("All", "", gray, false), ("Surface", "", g, false), ("Volume", "", g, false), ("Displacement", "", c(0x7a7ae0), false)]);
        let (a, b) = (sa[0], so[1]);
        let dx = ((b[0] - a[0]).abs() * 0.5).max(20.0);
        let (p1, p2) = ([a[0] + dx, a[1]], [b[0] - dx, b[1]]);
        let pts: Vec<[f32; 2]> = (0..=24).map(|i| {
            let t = i as f32 / 24.0;
            let u = 1.0 - t;
            [0, 1].map(|k| a[k] * u * u * u + p1[k] * 3.0 * u * u * t + p2[k] * 3.0 * u * t * t + b[k] * t * t * t)
        }).collect();
        let segs: Vec<[f32; 4]> = pts.windows(2).map(|q| [q[0][0], q[0][1], q[1][0], q[1][1]]).collect();
        d.lines(&segs, 1.6, g);
        d.clip = None;
        d.text(r[0] + 10.0, r[1] + r[3] - 9.0, "Cube  >  Cube  >  Material", 9.5, c(0xaaaaaa), 0);
    }

    // ───────────────────────── overlays (menus, dropdowns, toast, help) ─────────────────────────
    fn overlays(&mut self, d: &mut Dl, w: f32, h: f32) {
        if self.menu.is_some() || self.dd.is_some() || self.help {
            d.hit([0.0, 0.0, w, h], Act::CloseMenu);
        }
        if let Some((id, mx, my)) = self.menu {
            let items = menu_items(id);
            let r = [mx.min(w - 200.0), my, 196.0, items.len() as f32 * 20.0 + 8.0];
            d.rect(r, 5.0, c(0x1b1b1b));
            d.frame(r, 5.0, 1.0, c(0x3d3d3d));
            for (i, (n, k, cmd)) in items.iter().enumerate() {
                let ir = [r[0] + 4.0, r[1] + 4.0 + i as f32 * 20.0, r[2] - 8.0, 20.0];
                let hv = self.hov(ir);
                if hv {
                    d.rect(ir, 3.0, c(0x3d6fe0));
                }
                d.text(ir[0] + 10.0, ir[1] + 10.0, n, 10.5, if hv { c(0xffffff) } else { c(0xe4e4e4) }, 0);
                d.text(ir[0] + ir[2] - 8.0, ir[1] + 10.0, k, 9.0, if hv { c(0xd6e0ff) } else { c(0x8c8c8c) }, 2);
                d.hit(ir, Act::Cmd(*cmd));
            }
        }
        if let Some((key, opts, anchor)) = self.dd {
            let r = [anchor[0], anchor[1] + anchor[3] + 2.0, anchor[2].max(150.0), opts.len() as f32 * 19.0 + 6.0];
            d.rect(r, 4.0, c(0x1b1b1b));
            d.frame(r, 4.0, 1.0, c(0x3d3d3d));
            let cur = self.gv(key, 0.0) as usize;
            for (i, o) in opts.iter().enumerate() {
                let ir = [r[0] + 3.0, r[1] + 3.0 + i as f32 * 19.0, r[2] - 6.0, 19.0];
                if self.hov(ir) {
                    d.rect(ir, 3.0, c(0x3d6fe0));
                }
                d.text(ir[0] + 8.0, ir[1] + 9.5, o, 10.0, if i == cur { c(0x8fb0ff) } else { c(0xe4e4e4) }, 0);
                d.hit(ir, Act::Set(key, i));
            }
        }
        if self.help {
            let rows = [
                ("G / R / S", "Grab / rotate / scale (X Y Z axis)"), ("Tab", "Toggle Edit Mode / next object"), ("A · Alt A", "Select all / none (edit)"),
                ("O", "Proportional editing (edit)"), ("X / Del", "Delete"), ("H · Alt H · Shift H", "Hide · unhide · hide unselected"),
                ("1 3 7 (Ctrl) · 5 · 0", "Front / right / top · ortho · camera"), (". · Home", "Frame selected · reset view"),
                ("Shift Z · Alt Z", "Wireframe · X-Ray"), ("Space · Shift Space", "Play · play reverse"), ("[ ]  ·  Up / Down", "Step 1 · jump 10 frames"),
                ("I", "Insert / remove keyframe"), ("Q", "Cycle tool"), ("Shift Tab", "Toggle snap"), ("Ctrl Z · Ctrl Shift Z", "Undo · redo"),
                ("Ctrl S / O / N", "Save / open / new"), ("F12", "Render image"), ("Ctrl PgUp / PgDn", "Switch workspace"), ("F1 · ?", "This window"),
                ("MMB / Alt+LMB", "Orbit (Shift pan, Ctrl zoom)"), ("Wheel", "Zoom (Ctrl/Shift pan, Alt scrub)"),
            ];
            let r = [w / 2.0 - 230.0, h / 2.0 - (rows.len() as f32 * 9.0 + 24.0), 460.0, rows.len() as f32 * 18.0 + 40.0];
            d.rect(r, 6.0, c(0x1b1b1b));
            d.frame(r, 6.0, 1.0, c(0x3d3d3d));
            d.text(r[0] + 16.0, r[1] + 16.0, "Keyboard shortcuts  (click to close)", 11.0, c(0xffffff), 0);
            for (i, (k, v)) in rows.iter().enumerate() {
                let yy = r[1] + 38.0 + i as f32 * 18.0;
                d.text(r[0] + 16.0, yy, k, 10.0, c(0x8fb0ff), 0);
                d.text(r[0] + 190.0, yy, v, 10.0, c(0xe4e4e4), 0);
            }
        }
        if let Some((m, t)) = &self.toast {
            let a = (1.8 - t.elapsed().as_secs_f32()).clamp(0.0, 0.3) / 0.3;
            let tw = m.len() as f32 * 6.4 + 28.0;
            let r = [w / 2.0 - tw / 2.0, h - 52.0, tw, 24.0];
            d.rect(r, 5.0, Hsla { a, ..c(0x1b1b1b) });
            d.frame(r, 5.0, 1.0, Hsla { a, ..c(0x3d3d3d) });
            d.text(w / 2.0, h - 40.0, m, 11.0, Hsla { a, ..c(0xe4e4e4) }, 1);
        }
    }

    // ───────────────────────── input ─────────────────────────
    fn slide_set(&mut self, k: &'static str, lo: f32, hi: f32, dec: u8, x: f32, w: f32, px_: f32) {
        let f = ((px_ - x) / w.max(1.0)).clamp(0.0, 1.0);
        let mut v = lo + (hi - lo) * f;
        let p = 10f32.powi(dec as i32);
        v = (v * p).round() / p;
        self.sv(k, v);
    }

    fn do_act(&mut self, a: Act, p: [f32; 2], cx: &mut App) {
        let om = self.menu.take();
        let od = self.dd.take();
        if self.help {
            self.help = false;
            if matches!(a, Act::CloseMenu) {
                return;
            }
        }
        match a {
            Act::Noop | Act::CloseMenu => {}
            Act::Menu(id, x, y) => {
                if om.map(|q| q.0) != Some(id) {
                    self.menu = Some((id, x, y));
                }
            }
            Act::Dd(k, o, r) => {
                if od.map(|q| q.0) != Some(k) {
                    self.dd = Some((k, o, r));
                }
            }
            Act::Cmd(cmd) => self.exec(cmd, cx),
            Act::Tab(i) => self.switch_tab(i),
            Act::Sel(i) => {
                self.sel = Some(i);
                self.hidden[i] = false;
            }
            Act::Eye(i) => {
                self.hidden[i] = !self.hidden[i];
                if self.hidden[i] && self.sel == Some(i) {
                    self.sel = None;
                }
            }
            Act::Tool(i) => self.tool = i,
            Act::Brush(i) => {
                self.brush = i;
                self.say(BRUSHES[i]);
            }
            Act::Shade(i) => self.view.shading = i,
            Act::Vtog(k) => match k {
                0 => self.view.xray = !self.view.xray,
                1 => self.view.overlays = !self.view.overlays,
                _ => self.view.gizmo = !self.view.gizmo,
            },
            Act::VB(j) => match j {
                0 => self.drag = Some(Drag::Zoom),
                1 => self.drag = Some(Drag::Pan),
                2 => self.toggle_cam(),
                _ => {
                    self.view.ortho = !self.view.ortho;
                    self.view.cam = false;
                }
            },
            Act::PTab(i) => self.prop_tab = i,
            Act::Sec(k) => {
                let cur = self.sec.get(k).copied();
                let def = matches!(k, "Sampling" | "Format" | "Output" | "Passes" | "Surface" | "Transform");
                self.sec.insert(k, !cur.unwrap_or(def));
            }
            Act::Toggle(k) => {
                let v = self.gv(k, if matches!(k, "denoise" | "soft" | "p_comb") { 1.0 } else { 0.0 });
                self.sv(k, if v > 0.5 { 0.0 } else { 1.0 });
            }
            Act::Set(k, i) => self.sv(k, i as f32),
            Act::Slide(k, lo, hi, dec, x, w) => {
                self.slide_set(k, lo, hi, dec, x, w, p[0]);
                self.drag = Some(Drag::Slide(k, lo, hi, dec, x, w));
            }
            Act::Num(kind, ax) => {
                self.push_undo();
                let v = self.num_get(kind, ax as usize);
                self.drag = Some(Drag::Num(kind, ax, v, p[0]));
            }
            Act::Scrub(tr, ppf) => {
                self.set_frame(((p[0] - tr) / ppf - 18.5).round() as i32);
                self.drag = Some(Drag::Scrub(tr, ppf));
            }
            Act::Tr(i) => match i {
                0 => self.set_frame(1),
                1 => self.set_frame(self.frame - 10),
                2 => self.set_frame(self.frame - 1),
                3 => self.playing = if self.playing == -1 { 0 } else { -1 },
                4 => self.playing = if self.playing == 1 { 0 } else { 1 },
                5 => self.set_frame(self.frame + 1),
                6 => self.set_frame(self.frame + 10),
                _ => self.set_frame(250),
            },
            Act::Key => self.toggle_key(),
            Act::ShelfTab(i) => self.shelf = i,
        }
    }

    fn on_down(&mut self, e: &MouseDownEvent, cx: &mut App) {
        let p = [f32::from(e.position.x), f32::from(e.position.y)];
        self.mouse = p;
        self.last = p;
        self.mv = 0.0;
        let m = e.modifiers;
        if self.modal.is_some() {
            if e.button == MouseButton::Left {
                self.modal_end(true);
            } else if e.button == MouseButton::Right {
                self.modal_end(false);
            }
            return;
        }
        let vp = self.vp.filter(|v| inr(*v, p));
        if e.button == MouseButton::Left && !m.alt {
            let found = self.hits.iter().rev().find(|(r, _)| inr(*r, p)).map(|h| h.1);
            if let Some(a) = found {
                self.do_act(a, p, cx);
                return;
            }
            let Some(area) = vp else { return };
            if self.gizmo_on(area) {
                let g = self.gizmo_center(area);
                for a in self.gizmo_axes(area).iter().rev() {
                    if (a.x - p[0]).hypot(a.y - p[1]) <= a.r {
                        self.gz_axis = Some(a.d);
                        self.drag = Some(Drag::Giz);
                        return;
                    }
                }
                if (g[0] - p[0]).hypot(g[1] - p[1]) <= 32.0 {
                    self.gz_axis = None;
                    self.drag = Some(Drag::Giz);
                    return;
                }
            }
            if self.editing() {
                self.edit_click(area, p, m.shift);
            } else if self.sculpt {
                if self.sculpt_ok() {
                    self.push_undo();
                    self.drag = Some(Drag::Sculpt);
                    self.sculpt_at(area, p, [0.0, 0.0]);
                }
            } else if self.tool == 6 {
                self.ann.push(vec![p]);
                self.drag = Some(Drag::Annot);
            } else if self.tool == 7 {
                if let Some(q) = self.unproject(area, p) {
                    if self.meas.len() >= 2 {
                        self.meas.clear();
                    }
                    self.meas.push(q);
                }
            } else if self.tool == 8 {
                if let Some(q) = self.unproject(area, p) {
                    if self.deleted[1] {
                        self.push_undo();
                        self.deleted[1] = false;
                        self.hidden[1] = false;
                        self.pos[1] = [q[0], q[1], 0.0];
                        self.sel = Some(1);
                        self.say("Cube added");
                    } else {
                        self.say("The Cube is already in the scene");
                    }
                }
            } else if self.tool == 1 {
                if let Some(q) = self.unproject(area, p) {
                    self.cursor = q;
                }
            } else {
                self.sel = self.pick(area, p);
            }
            return;
        }
        if vp.is_some() && (e.button == MouseButton::Middle || (e.button == MouseButton::Left && m.alt)) {
            self.drag = Some(if m.shift { Drag::Pan } else if m.control || m.platform { Drag::Zoom } else { Drag::Orbit });
            if matches!(self.drag, Some(Drag::Orbit)) && self.view.cam {
                let (y, pi, _) = self.cam_orient();
                self.view.yaw = y;
                self.view.pit = pi;
            }
        }
    }

    fn on_move(&mut self, e: &MouseMoveEvent) {
        let p = [f32::from(e.position.x), f32::from(e.position.y)];
        self.mouse = p;
        let (dx, dy) = (p[0] - self.last[0], p[1] - self.last[1]);
        self.last = p;
        self.mv += dx.abs() + dy.abs();
        if e.pressed_button.is_none() && self.drag.is_some() {
            self.drag = None;
        }
        if self.modal.is_some() {
            self.modal_update();
            return;
        }
        match self.drag {
            Some(Drag::Orbit) => self.orbit(dx, dy),
            Some(Drag::Giz) => {
                if self.mv >= 4.0 {
                    self.orbit(dx, dy);
                }
            }
            Some(Drag::Pan) => {
                if let Some(a) = self.vp {
                    let pr = self.proj(a);
                    let b = basis(self.view.yaw, self.view.pit);
                    let k = self.view.dist / pr.fp;
                    self.view.cam = false;
                    for i in 0..3 {
                        self.view.t[i] += (-b.r[i] * dx + b.u[i] * dy) * k;
                    }
                }
            }
            Some(Drag::Zoom) => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * (-dy * 0.008).exp()).clamp(0.05, 80.0);
            }
            Some(Drag::Sculpt) => {
                if let Some(a) = self.vp {
                    self.sculpt_at(a, p, [dx, dy]);
                }
            }
            Some(Drag::Annot) => {
                if let Some(s) = self.ann.last_mut() {
                    if s.last().is_none_or(|l| (l[0] - p[0]).hypot(l[1] - p[1]) > 2.0) {
                        s.push(p);
                    }
                }
            }
            Some(Drag::Slide(k, lo, hi, dec, x, w)) => self.slide_set(k, lo, hi, dec, x, w, p[0]),
            Some(Drag::Num(kind, ax, v0, x0)) => {
                let speed = match kind { 0 => 0.02, 1 => 0.5, _ => 0.01 };
                self.num_set(kind, ax as usize, v0 + (p[0] - x0) * speed);
            }
            Some(Drag::Scrub(tr, ppf)) => self.set_frame(((p[0] - tr) / ppf - 18.5).round() as i32),
            None => {}
        }
    }
    fn orbit(&mut self, dx: f32, dy: f32) {
        self.view.cam = false;
        self.view.ortho = false;
        let sg = if self.view.pit.cos() < 0.0 { -1.0 } else { 1.0 };
        self.view.yaw -= dx * 0.0075 * sg;
        self.view.pit += dy * 0.0075;
    }
    fn on_up(&mut self, _e: &MouseUpEvent) {
        if let Some(Drag::Giz) = self.drag {
            if self.mv < 4.0 {
                if let Some(d) = self.gz_axis.take() {
                    self.snap_view(d);
                }
            }
        }
        self.drag = None;
    }
    fn on_scroll(&mut self, e: &ScrollWheelEvent) {
        let p = [f32::from(e.position.x), f32::from(e.position.y)];
        let dy = f32::from(e.delta.pixel_delta(px(16.0)).y);
        let m = e.modifiers;
        if m.alt {
            if dy != 0.0 {
                self.set_frame(self.frame + if dy < 0.0 { 1 } else { -1 });
            }
            return;
        }
        if self.vp.is_some_and(|v| inr(v, p)) && dy != 0.0 {
            let v = &mut self.view;
            v.cam = false;
            if m.control || m.shift {
                let b = basis(v.yaw, v.pit);
                let ax = if m.control { b.r } else { b.u };
                let k = -dy * v.dist * 0.002 / v.zoom;
                for i in 0..3 {
                    v.t[i] += ax[i] * k;
                }
            } else {
                v.zoom = (v.zoom * (dy * 0.0052).exp()).clamp(0.05, 80.0);
            }
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, cx: &mut App) {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        let rep = e.is_held;
        if self.modal.is_some() {
            match k {
                "escape" => self.modal_end(false),
                "enter" | "space" => self.modal_end(true),
                "x" | "y" | "z" if !rep => {
                    let a = ["x", "y", "z"].iter().position(|q| *q == k).unwrap_or(0) as i32;
                    if let Some(mo) = self.modal.as_mut() {
                        mo.ax = if mo.ax == a { -1 } else { a };
                    }
                    self.modal_update();
                }
                _ => {}
            }
            return;
        }
        if k == "escape" {
            if self.menu.is_some() || self.dd.is_some() || self.help {
                self.menu = None;
                self.dd = None;
                self.help = false;
            } else if self.playing != 0 {
                self.playing = 0;
            }
            return;
        }
        let over_vp = self.vp.is_some_and(|v| inr(v, self.mouse));
        if ctrl && !m.alt {
            match k {
                "z" if !rep => {
                    if m.shift { self.redo_step() } else { self.undo_step() }
                }
                "s" if !rep => self.save_scene(),
                "o" if !rep => self.open_scene(),
                "n" if !rep => {
                    self.reset_scene();
                    self.say("Scene reset");
                }
                "pagedown" => self.switch_tab((self.tab + 1) % 5),
                "pageup" => self.switch_tab((self.tab + 4) % 5),
                _ => {}
            }
            if over_vp && matches!(k, "1" | "3" | "7") {
                self.snap_view(match k { "1" => [0., 1., 0.], "3" => [-1., 0., 0.], _ => [0., 0., -1.] });
            }
            let _ = cx;
            return;
        }
        match k {
            "f1" => self.help = !self.help,
            "/" if m.shift => self.help = !self.help,
            "f12" => self.exec(Cmd::Render, cx),
            "space" if !rep => self.playing = if self.playing != 0 { 0 } else if m.shift { -1 } else { 1 },
            "[" => self.set_frame(self.frame - 1),
            "]" => self.set_frame(self.frame + 1),
            "up" if !m.shift => self.set_frame(self.frame + 10),
            "down" if !m.shift => self.set_frame(self.frame - 10),
            "left" if m.shift => self.set_frame(1),
            "right" if m.shift => self.set_frame(250),
            "i" if !rep => self.toggle_key(),
            "q" if !rep => self.tool = (self.tool + 1) % 9,
            "tab" if m.shift => self.exec(Cmd::Snap, cx),
            "tab" if !rep => {
                if self.edit || self.sculpt {
                    self.set_mode(0);
                } else if self.sel == Some(1) {
                    self.set_mode(1);
                } else {
                    self.sel_next();
                }
            }
            "a" if m.alt && !self.edit && !rep => self.sel = None,
            "h" if !rep => {
                if m.alt {
                    self.hidden = [false; 3];
                } else if m.shift {
                    self.exec(Cmd::HideUns, cx);
                } else {
                    self.exec(Cmd::HideSel, cx);
                }
            }
            _ => {}
        }
        if !over_vp || m.control {
            return;
        }
        let Some(area) = self.vp else { return };
        if m.alt && !m.shift {
            match k {
                "g" => self.clear_xf(0),
                "r" => self.clear_xf(1),
                "s" => self.clear_xf(2),
                "z" => self.view.xray = !self.view.xray,
                "a" if self.edit => self.evs = [false; 8],
                _ => {}
            }
            return;
        }
        if m.alt && m.shift && k == "z" {
            self.view.overlays = !self.view.overlays;
            return;
        }
        if m.shift {
            match k {
                "z" => self.view.shading = if self.view.shading == 0 { 1 } else { 0 },
                "c" => {
                    self.cursor = [0.0; 3];
                    self.view.t = [0.0; 3];
                    self.view.zoom = 1.0;
                }
                _ => {}
            }
            return;
        }
        if self.sculpt {
            let b = match k { "x" => Some(0), "c" => Some(1), "g" => Some(2), "s" => Some(3), "m" => Some(4), _ => None };
            if let Some(b) = b {
                self.brush = b;
                self.say(BRUSHES[b]);
                return;
            }
        } else {
            match k {
                "g" if !rep => return self.modal_start('g'),
                "r" if !rep => return self.modal_start('r'),
                "s" if !rep => return self.modal_start('s'),
                _ => {}
            }
        }
        match k {
            "o" if self.edit => {
                let v = self.gv("prop_on", 0.0);
                self.sv("prop_on", 1.0 - v);
                self.say(if v > 0.5 { "Proportional Editing Off" } else { "Proportional Editing On" });
            }
            "a" if self.edit => self.evs = [true; 8],
            "1" => self.snap_view([0., -1., 0.]),
            "3" => self.snap_view([1., 0., 0.]),
            "7" => self.snap_view([0., 0., 1.]),
            "5" => {
                self.view.ortho = !self.view.ortho;
                self.view.cam = false;
            }
            "0" => self.toggle_cam(),
            "." => self.frame_selected(),
            "home" => self.exec(Cmd::ResetView, cx),
            "=" | "+" => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * 1.25).min(80.0);
            }
            "-" => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * 0.8).max(0.05);
            }
            "x" | "delete" if !self.edit && !self.sculpt => self.delete_sel(),
            _ => {}
        }
        let _ = area;
    }
}

// ───────────────────────── gpui glue ─────────────────────────
impl Render for Blender {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sz = window.viewport_size();
        let (w, h) = (f32::from(sz.width), f32::from(sz.height));
        self.tick(window);
        let mut dl = self.build(w, h);
        self.hits = std::mem::take(&mut dl.hits);

        let mut root = div()
            .relative()
            .size_full()
            .bg(c(0x181818))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _w, cx| {
                this.on_key(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _w, cx| {
                this.on_up(e);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, e: &MouseUpEvent, _w, cx| {
                this.on_up(e);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                this.on_move(e);
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _w, cx| {
                this.on_scroll(e);
                cx.notify();
            }));

        for layer in dl.layers {
            let prims = layer.prims;
            root = root.child(
                canvas(
                    |_b: Bounds<Pixels>, _w: &mut Window, _c: &mut App| (),
                    move |b: Bounds<Pixels>, _: (), win: &mut Window, _c: &mut App| paint_prims(&prims, b.origin, win),
                )
                .absolute()
                .size_full(),
            );
            for l in layer.lbls {
                root = root.child(lbl_div(l));
            }
        }
        root
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1293.0), px(727.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Blender 6.0 UI".into()), ..Default::default() }),
                ..Default::default()
            },
            |_window, cx| cx.new(|cx| Blender::new(cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}