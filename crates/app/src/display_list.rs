use crate::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

// ───────────────────────── display list ─────────────────────────

/// Paths tessellated once and replayed while the paint origin, the UI scale and the line width stay the same.
/// A 100 000 face cage draws about as many edges as a frame can bear; building those paths again on every
/// mouse move was most of the lag. One cache belongs to one cached piece of geometry (it is dropped with it).
#[derive(Default)]
pub(crate) struct PathCache {
    built: RefCell<Option<([u32; 4], Vec<gpui::Path<Pixels>>)>>,
}

impl PathCache {
    fn paint(&self, key: [u32; 4], window: &mut Window, col: Hsla, build: impl FnOnce() -> Vec<gpui::Path<Pixels>>) {
        let mut slot = self.built.borrow_mut();
        if slot.as_ref().is_none_or(|(k, _)| *k != key) {
            *slot = Some((key, build()));
        }
        if let Some((_, paths)) = slot.as_ref() {
            for p in paths {
                window.paint_path(p.clone(), col);
            }
        }
    }
}

/// How many polygons share one filled path (a filled path uses the even-odd rule, so overlapping tints in
/// one path would cancel; small groups keep that to a few X-ray faces).
const TINT_GROUP: usize = 16;

pub(crate) enum Prim {
    /// Segments that are already clipped to the viewport and finite, shared with a cache; their paths are cached too.
    CLines { s: Rc<Vec<[f32; 4]>>, w: f32, col: Hsla, cache: Rc<PathCache> },
    /// Many filled polygons of one colour (the face tint), shared with a cache; their paths are cached too.
    CTint { polys: Rc<Vec<Vec<[f32; 2]>>>, col: Hsla, cache: Rc<PathCache> },
    Rect { r: R4, rad: f32, col: Hsla, bw: f32, bc: Hsla },
    Poly { p: Vec<[f32; 2]>, col: Hsla },
    Lines { s: Vec<[f32; 4]>, w: f32, col: Hsla },
    /// Many round dots of one size and colour, painted as rounded quads (one cheap quad each, no path to
    /// tessellate): the points of a dense mesh.
    Dots { p: Vec<[f32; 2]>, r: f32, col: Hsla },
    /// A premultiplied-BGRA image (the GPU-rendered solid) covering `r`.
    Img { r: R4, img: std::sync::Arc<gpui::RenderImage> },
}
pub(crate) struct Lbl {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) s: String,
    pub(crate) sz: f32,
    pub(crate) col: Hsla,
    pub(crate) al: u8,
}
#[derive(Default)]
pub(crate) struct Layer {
    pub(crate) prims: Vec<Prim>,
    pub(crate) lbls: Vec<Lbl>,
}


pub(crate) struct Dl {
    pub(crate) layers: Vec<Layer>,
    pub(crate) li: usize,
    pub(crate) hits: Vec<(R4, Act)>,
    pub(crate) clip: Option<R4>,
    /// Hover labels: (area, text). The overlay shows the last one under the mouse.
    pub(crate) tips: Vec<(R4, String)>,
}
impl Dl {
    pub(crate) fn new() -> Self {
        Dl { layers: vec![Layer::default(), Layer::default()], li: 0, hits: vec![], clip: None, tips: vec![] }
    }
    pub(crate) fn cur(&mut self) -> &mut Layer {
        let i = self.li;
        &mut self.layers[i]
    }
    pub(crate) fn hit(&mut self, r: R4, a: Act) {
        self.hits.push((r, a));
    }
    pub(crate) fn tip(&mut self, r: R4, s: &str) {
        self.tips.push((r, s.to_string()));
    }
    pub(crate) fn rect(&mut self, r: R4, rad: f32, col: Hsla) {
        self.rect_b(r, rad, col, 0.0, none());
    }
    pub(crate) fn frame(&mut self, r: R4, rad: f32, w: f32, col: Hsla) {
        self.rect_b(r, rad, none(), w, col);
    }
    pub(crate) fn rect_b(&mut self, r: R4, rad: f32, col: Hsla, bw: f32, bc: Hsla) {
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
    pub(crate) fn image(&mut self, r: R4, img: std::sync::Arc<gpui::RenderImage>) {
        if r[2] > 0.0 && r[3] > 0.0 {
            self.cur().prims.push(Prim::Img { r, img });
        }
    }
    pub(crate) fn lines(&mut self, segs: &[[f32; 4]], w: f32, col: Hsla) {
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
    /// [`Self::lines`] for segments a cache already clipped (to the viewport) and filtered: nothing is copied here and
    /// the built path is kept in `cache` between frames.
    pub(crate) fn lines_cached(&mut self, segs: &Rc<Vec<[f32; 4]>>, w: f32, col: Hsla, cache: &Rc<PathCache>) {
        if !segs.is_empty() {
            self.cur().prims.push(Prim::CLines { s: segs.clone(), w, col, cache: cache.clone() });
        }
    }
    /// Filled polygons from a cache (already clipped and checked), painted from cached paths.
    pub(crate) fn tint_cached(&mut self, polys: &Rc<Vec<Vec<[f32; 2]>>>, col: Hsla, cache: &Rc<PathCache>) {
        if !polys.is_empty() {
            self.cur().prims.push(Prim::CTint { polys: polys.clone(), col, cache: cache.clone() });
        }
    }
    pub(crate) fn dots(&mut self, pts: &[[f32; 2]], r: f32, col: Hsla) {
        let p: Vec<[f32; 2]> = pts
            .iter()
            .copied()
            .filter(|q| q[0].is_finite() && q[1].is_finite() && self.clip.is_none_or(|cr| inr(cr, *q)))
            .collect();
        if !p.is_empty() {
            self.cur().prims.push(Prim::Dots { p, r, col });
        }
    }
    pub(crate) fn line(&mut self, a: [f32; 2], b: [f32; 2], w: f32, col: Hsla) {
        self.lines(&[[a[0], a[1], b[0], b[1]]], w, col);
    }
    pub(crate) fn dashed(&mut self, a: [f32; 2], b: [f32; 2], w: f32, col: Hsla, dash: f32) {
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
    pub(crate) fn poly(&mut self, p: &[[f32; 2]], col: Hsla) {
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
    pub(crate) fn circle_pts(ctr: [f32; 2], r: f32) -> Vec<[f32; 2]> {
        let n = if r < 4.0 { 10 } else { 24 };
        (0..n).map(|i| {
            let a = i as f32 / n as f32 * TAU;
            [ctr[0] + a.cos() * r, ctr[1] + a.sin() * r]
        }).collect()
    }
    pub(crate) fn circle(&mut self, ctr: [f32; 2], r: f32, col: Hsla) {
        let p = Self::circle_pts(ctr, r);
        self.poly(&p, col);
    }
    pub(crate) fn ring(&mut self, ctr: [f32; 2], r: f32, w: f32, col: Hsla) {
        let p = Self::circle_pts(ctr, r);
        let segs: Vec<[f32; 4]> = (0..p.len()).map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            [a[0], a[1], b[0], b[1]]
        }).collect();
        self.lines(&segs, w, col);
    }
    pub(crate) fn text(&mut self, x: f32, cy: f32, s: &str, sz: f32, col: Hsla, al: u8) {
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
    /// Viewport info text the way Blender draws it: crisp text over ONE soft drop shadow (a faint black copy a little
    /// down and to the right, and a fainter one further out for the blur). More copies smear the letters.
    pub(crate) fn text_outlined(&mut self, x: f32, cy: f32, s: &str, sz: f32, col: Hsla, al: u8) {
        self.text(x + 1.2, cy + 1.2, s, sz, ca(0x000000, 0.18), al);
        self.text(x + 0.7, cy + 0.7, s, sz, ca(0x000000, 0.5), al);
        self.text(x, cy, s, sz, col, al);
    }
    pub(crate) fn tri(&mut self, ctr: [f32; 2], s: f32, dir: f32, col: Hsla) {
        self.poly(&[[ctr[0] + dir * s, ctr[1]], [ctr[0] - dir * s * 0.7, ctr[1] - s], [ctr[0] - dir * s * 0.7, ctr[1] + s]], col);
    }
    pub(crate) fn chevron(&mut self, p: [f32; 2]) {
        self.lines(&[[p[0] - 2.5, p[1] - 1.5, p[0], p[1] + 1.0], [p[0], p[1] + 1.0, p[0] + 2.5, p[1] - 1.5]], 1.0, c(0xaaaaaa));
    }
}

pub(crate) fn paint_prims(prims: &[Prim], o: Point<Pixels>, ui: f32, window: &mut Window) {
    let pt = |x: f32, y: f32| point(o.x + px(x * ui), o.y + px(y * ui));
    let key = |w: f32| [f32::from(o.x).to_bits(), f32::from(o.y).to_bits(), ui.to_bits(), w.to_bits()];
    for p in prims {
        match p {
            Prim::CLines { s, w, col, cache } => cache.paint(key(*w), window, *col, || {
                let mut pb = PathBuilder::stroke(px(*w * ui));
                for g in s.iter() {
                    pb.move_to(pt(g[0], g[1]));
                    pb.line_to(pt(g[2], g[3]));
                }
                pb.build().map(|p| vec![p]).unwrap_or_default()
            }),
            Prim::CTint { polys, col, cache } => cache.paint(key(0.0), window, *col, || {
                let mut out = vec![];
                for group in polys.chunks(TINT_GROUP) {
                    let mut pb = PathBuilder::fill();
                    for poly in group {
                        pb.move_to(pt(poly[0][0], poly[0][1]));
                        for q in &poly[1..] {
                            pb.line_to(pt(q[0], q[1]));
                        }
                        pb.close();
                    }
                    if let Ok(path) = pb.build() {
                        out.push(path);
                    }
                }
                out
            }),
            Prim::Rect { r, rad, col, bw, bc } => {
                let b = Bounds::new(pt(r[0], r[1]), size(px(r[2] * ui), px(r[3] * ui)));
                let mut q = fill(b, *col);
                q.corner_radii = Corners::all(px(*rad * ui));
                if *bw > 0.0 {
                    q.border_widths = Edges::all(px(*bw * ui));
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
            Prim::Img { r, img } => {
                let b = Bounds::new(pt(r[0], r[1]), size(px(r[2] * ui), px(r[3] * ui)));
                let _ = window.paint_image(b, Corners::all(px(0.0)), img.clone(), 0, false);
            }
            Prim::Dots { p, r, col } => {
                for q in p {
                    let b = Bounds::new(pt(q[0] - r, q[1] - r), size(px(r * 2.0 * ui), px(r * 2.0 * ui)));
                    let mut quad = fill(b, *col);
                    quad.corner_radii = Corners::all(px(*r * ui));
                    window.paint_quad(quad);
                }
            }
            Prim::Lines { s, w, col } => {
                let mut pb = PathBuilder::stroke(px(*w * ui));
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

pub(crate) fn lbl_div(l: Lbl, s: f32) -> gpui::Div {
    let d = div()
        .absolute()
        .left(px(l.x * s))
        .top(px(l.y * s))
        .w(px(l.w * s))
        .h(px(l.h * s))
        .flex()
        .items_center()
        .text_size(px(l.sz * s))
        .text_color(l.col)
        .whitespace_nowrap();
    let d = match l.al {
        0 => d.justify_start(),
        1 => d.justify_center(),
        _ => d.justify_end(),
    };
    d.child(SharedString::from(l.s))
}
