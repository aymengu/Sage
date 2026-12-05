//! Per-view cache of the CPU work behind the edit overlay and the Object Mode outline.
//!
//! Building the occluder (every face drawn into a depth buffer), working out which edges and points are
//! seen, and clipping every edge against the depth buffer cost time in proportion to the face count. All of
//! it used to run again on every mouse move, although a hover changes nothing it depends on. The result is
//! now kept under a fingerprint of everything it depends on (view, viewport, X-ray, object transform and the
//! whole edit mesh), so only a real change pays for it. Not saved, not shared: one entry, rebuilt on a miss.
//!
//! What is drawn is cached as well, not only what is computed: segments are clipped to the viewport once,
//! shared with the display list (no per-frame copy) and their stroked paths are tessellated once
//! (`PathCache`); points are projected once; the picked edges and the face tint are kept under a hash of
//! the selection. A frame that changes nothing in the picture therefore only replays what is cached.

use super::occlude::Occluder;
use crate::prelude::*;
use forge_geometry::fast::{FastSet, Fp};
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

type Topo = (Vec<bool>, Vec<(usize, usize)>);
type Segs = Rc<Vec<[f32; 4]>>;
type Polys = Rc<Vec<Vec<[f32; 2]>>>;

/// The projected points of the edit mesh: one screen position per point (`NaN` = not shown), and whether the mesh
/// has so many visible points that only picked ones get a dot (`DENSE_POINTS`).
pub(crate) struct Points {
    pub(crate) dense: bool,
    /// How many points are shown at all (the others are `NaN`).
    pub(crate) shown: usize,
    pub(crate) screen: Vec<[f32; 2]>,
}

/// What the overlay needs from the edit mesh for one view.
pub(crate) struct EditOverlay {
    pub(crate) key: u64,
    /// The depth buffer of the edit mesh (`None` in X-ray, or before the viewport is known). Built on first use
    /// (`occ`): with GPU Edit Wire the frame itself never needs it, only picking and the CPU overlay do, and then the
    /// GPU rasterises it (`occluder_gpu`).
    occ: OnceCell<Option<Occluder>>,
    verts: OnceCell<Vec<V3>>,
    topo: OnceCell<Topo>,
    segs: OnceCell<Segs>,
    wire: OnceCell<Segs>,
    edge_set: OnceCell<FastSet<(usize, usize)>>,
    face_dots: OnceCell<Vec<(usize, [f32; 2])>>,
    points: OnceCell<Points>,
    /// Tessellated paths of `segs` and `wire` (only one of them is drawn in a given mode).
    pub(crate) seg_paths: Rc<PathCache>,
    pub(crate) wire_paths: Rc<PathCache>,
    /// Picked edges and face tint, each with the hash of the selection it was built for.
    chosen: RefCell<Option<(u64, Segs, Rc<PathCache>)>>,
    tint: RefCell<Option<(u64, Polys, Rc<PathCache>)>>,
}

/// The cache slots on `Blender`.
#[derive(Default)]
pub(crate) struct OverlayCache {
    edit: RefCell<Option<Rc<EditOverlay>>>,
    outline: RefCell<Option<(u64, Segs, Rc<PathCache>)>>,
    /// The depth buffer of the whole scene (`occluder_scene`) under a key of the view, the edit mesh and every other
    /// visible mesh, so the several callers of one frame (and idle / hover frames) share one fill.
    pub(crate) scene_occ: RefCell<Option<(u64, Rc<super::occlude::Occluder>)>>,
    /// Fingerprints of the edit mesh's points and of its faces, kept ONLY while a frame is being built (between
    /// `begin_frame` and `end_frame` in `render`, where nothing writes the edit mesh): the overlay key, the outline,
    /// the scene occluder and the GPU solid key each hashed the whole mesh again in the same frame.
    frame_open: std::cell::Cell<bool>,
    mesh_fp: std::cell::Cell<Option<(u64, u64)>>,
    /// The dense overlay drawn into one image, with the key it was drawn for, and the images to hand back to the window.
    image: RefCell<Option<(u64, std::sync::Arc<gpui::RenderImage>)>>,
    retired: RefCell<Vec<std::sync::Arc<gpui::RenderImage>>>,
    /// Timings shown in the viewport stats while editing (measured, not guessed).
    pub(crate) prof: Prof,
}

/// A number that keeps a running average of the values it is given.
#[derive(Default)]
pub(crate) struct Avg(std::cell::Cell<f32>);

impl Avg {
    pub(crate) fn ema(&self, v: f32) {
        let old = self.0.get();
        self.0.set(if old == 0.0 { v } else { old * 0.8 + v * 0.2 });
    }
    pub(crate) fn get(&self) -> f32 {
        self.0.get()
    }
}

/// Milliseconds: the overlay key hash, the GPU solid's key hash, the last occluder build, drawing the edit overlay.
#[derive(Default)]
pub(crate) struct Prof {
    pub(crate) key_ms: Avg,
    pub(crate) gpu_key_ms: Avg,
    pub(crate) occluder_ms: std::cell::Cell<f32>,
    pub(crate) draw_ms: Avg,
}

/// Clip segments to the viewport and drop broken or tiny ones, once, so the display list can take them as they are.
fn clip_segments(segs: Vec<[f32; 4]>, vp: Option<R4>) -> Segs {
    Rc::new(
        segs.into_iter()
            .filter_map(|g| {
                let g = match vp {
                    Some(r) => clip_seg(r, [g[0], g[1]], [g[2], g[3]])?,
                    None => g,
                };
                (g.iter().all(|v| v.is_finite()) && (g[2] - g[0]).hypot(g[3] - g[1]) > 0.05).then_some(g)
            })
            .collect(),
    )
}

/// Splits `0..n` into one range per thread (a single range below `PAR_MIN` items) and joins what `f` returns, in
/// order, so the result equals the serial `f(0..n)`.
fn par_ranges<T: Send>(n: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    par_ranges_min(n, 50_000, f)
}

/// `par_ranges` with its own threshold (the item count from which threads are used).
fn par_ranges_min<T: Send>(n: usize, par_min: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let threads = if n < par_min { 1 } else { std::thread::available_parallelism().map_or(1, |t| t.get()).min(8) };
    if threads <= 1 {
        return f(0..n);
    }
    let per = n.div_ceil(threads);
    std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads)
            .map(|t| {
                let f = &f;
                sc.spawn(move || f((t * per).min(n)..((t + 1) * per).min(n)))
            })
            .collect();
        let mut out = Vec::new();
        for h in hs {
            out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        out
    })
}

/// A cheap hash of a set of numbers, to tell a changed selection from the same one.
fn hash_pairs<'a>(n: usize, it: impl Iterator<Item = &'a (usize, usize)>) -> u64 {
    let mut h = Fp::new();
    h.usize(n);
    for (a, b) in it {
        h.usize(*a).usize(*b);
    }
    h.finish()
}

impl EditOverlay {
    /// The depth buffer of the edit mesh for this view, filled the first time something asks (picking, the CPU
    /// overlay); `None` in X-ray or before the viewport is known.
    pub(crate) fn occ(&self, b: &Blender, pr: &Proj) -> Option<&Occluder> {
        self.occ
            .get_or_init(|| {
                let t = Instant::now();
                let occ = b.occluder_gpu(pr).or_else(|| b.occluder_from(pr, self.verts(b), &b.ed.mesh.faces));
                b.ovc.prof.occluder_ms.set(t.elapsed().as_secs_f32() * 1e3);
                occ
            })
            .as_ref()
    }

    /// The edit mesh's points in world space (the object transform applied), once per view.
    pub(crate) fn verts(&self, b: &Blender) -> &[V3] {
        self.verts.get_or_init(|| b.cube_world(&b.ed.mesh.pos))
    }

    /// The visible points (flag per point) and visible edges, as `edit_topo_with` finds them.
    pub(crate) fn topo(&self, b: &Blender, pr: &Proj) -> &Topo {
        self.topo.get_or_init(|| {
            let _s = super::bench::span("edit_topo");
            b.edit_topo_with(pr, self.verts(b), self.occ(b, pr))
        })
    }

    /// The visible edges as unordered `(low, high)` pairs.
    pub(crate) fn edge_set(&self, b: &Blender, pr: &Proj) -> &FastSet<(usize, usize)> {
        self.edge_set.get_or_init(|| self.topo(b, pr).1.iter().map(|(x, y)| (*x.min(y), *x.max(y))).collect())
    }

    /// Screen segments of the given edges, hidden parts cut away, clipped to the viewport. On a dense mesh
    /// (`DENSE_EDGES`) the edges too short to see are left out, and above `MAX_DRAWN_EDGES` only the longest
    /// on screen are kept; edges outside the viewport always are.
    fn build_segs(&self, b: &Blender, pr: &Proj, edges: &[(usize, usize)]) -> Segs {
        let verts = self.verts(b);
        let dense = edges.len() > DENSE_EDGES;
        // First pass: cheap, one projection per edge. Which edges are worth the (dearer) hidden-part cut?
        // Threaded over runs of edges (each edge is independent); the runs are joined in order, so `cand` is the
        // same list the serial loop built.
        let vp = b.vp;
        let mut cand: Vec<(f32, u32)> = par_ranges(edges.len(), |r| {
            let mut out = Vec::with_capacity(r.len().min(1 << 20));
            for i in r {
                let (a, c) = edges[i];
                let Some(l) = pr.line(verts[a], verts[c]) else { continue };
                if let Some(r) = vp {
                    // Wholly beyond one side of the viewport: nothing of it could show.
                    if (l[0] < r[0] && l[2] < r[0]) || (l[0] > r[0] + r[2] && l[2] > r[0] + r[2]) || (l[1] < r[1] && l[3] < r[1]) || (l[1] > r[1] + r[3] && l[3] > r[1] + r[3]) {
                        continue;
                    }
                }
                let len = (l[2] - l[0]).hypot(l[3] - l[1]);
                if dense && len < DENSE_MIN_EDGE_PX {
                    continue;
                }
                out.push((len, i as u32));
            }
            out
        });
        if dense && cand.len() > MAX_DRAWN_EDGES {
            cand.select_nth_unstable_by(MAX_DRAWN_EDGES, |x, y| y.0.total_cmp(&x.0));
            cand.truncate(MAX_DRAWN_EDGES);
            cand.sort_unstable_by_key(|c| c.1);
        }
        // The hidden-part cut of each chosen edge (a run of depth-buffer samples) is independent of the others, so the
        // runs of `cand` go to threads and their segments are joined in order: the same list as the serial loop.
        let occ = self.occ(b, pr);
        let cand = &cand;
        let out: Vec<[f32; 4]> = par_ranges_min(cand.len(), 20_000, |r| {
            let mut out: Vec<[f32; 4]> = Vec::with_capacity(r.len());
            for &(_, i) in &cand[r] {
                let (a, c) = edges[i as usize];
                match occ {
                    Some(o) => o.segments_into(pr, verts[a], verts[c], &mut out),
                    None => out.extend(pr.line(verts[a], verts[c])),
                }
            }
            out
        });
        clip_segments(out, b.vp)
    }

    /// Screen segments of every visible edge (the edit wire).
    pub(crate) fn segs(&self, b: &Blender, pr: &Proj) -> &Segs {
        self.segs.get_or_init(|| {
            let edges = &self.topo(b, pr).1;
            let _s = super::bench::span("edit_segs");
            self.build_segs(b, pr, edges)
        })
    }

    /// Screen segments of every edge of the mesh, each once, hidden parts cut away (the object's own wire in
    /// wireframe / X-ray, Object Mode).
    pub(crate) fn wire(&self, b: &Blender, pr: &Proj) -> &Segs {
        self.wire.get_or_init(|| {
            let n = b.ed.mesh.pos.len();
            // The edge list depends on the faces only, so it is built once per topology (the same cache the edit
            // visibility uses) instead of hashing every edge on each rebuild; same edges in the same order.
            let faces_edges = forge_geometry::edit_visibility::unique_face_edges_cached(&b.ed.mesh.faces, b.edit_mesh_fp().1);
            let fe: &[(u32, u32)] = &faces_edges;
            let mut edges: Vec<(usize, usize)> = par_ranges(fe.len(), |r| {
                fe[r].iter().filter(|(a, c)| (*a as usize) < n && (*c as usize) < n).map(|(a, c)| (*a as usize, *c as usize)).collect()
            });
            // Loose edges belong to no face and are unique (a set), so they need no check against the face edges.
            edges.extend(b.ed.mesh.loose.iter().filter(|(a, c)| *a < n && *c < n).copied());
            self.build_segs(b, pr, &edges)
        })
    }

    /// The picked edges that are seen, cut like the wire, kept while the selection stays the same.
    pub(crate) fn chosen(&self, b: &Blender, pr: &Proj) -> Option<(Segs, Rc<PathCache>)> {
        let sel = &b.ed.select.edges;
        if sel.is_empty() {
            return None;
        }
        let key = hash_pairs(sel.len(), sel.iter());
        if let Some((k, s, p)) = self.chosen.borrow().as_ref() {
            if *k == key {
                return Some((s.clone(), p.clone()));
            }
        }
        let seen = self.edge_set(b, pr);
        let verts = self.verts(b);
        let mut out = vec![];
        for (a, c) in sel.iter().filter(|e| seen.contains(*e)) {
            match self.occ(b, pr) {
                Some(o) => o.segments_into(pr, verts[*a], verts[*c], &mut out),
                None => out.extend(pr.line(verts[*a], verts[*c])),
            }
        }
        let (segs, paths) = (clip_segments(out, b.vp), Rc::new(PathCache::default()));
        *self.chosen.borrow_mut() = Some((key, segs.clone(), paths.clone()));
        Some((segs, paths))
    }

    /// Face mode: the tint polygons of the picked faces that are mostly seen (a concave face as triangles, so the
    /// tint cannot spill into a notch), clipped to the viewport, kept while the selection stays the same.
    pub(crate) fn tint(&self, b: &Blender, pr: &Proj) -> Option<(Polys, Rc<PathCache>)> {
        let sel = &b.ed.select.faces;
        if sel.is_empty() {
            return None;
        }
        let mut h = Fp::new();
        h.usize(sel.len());
        for i in sel {
            h.usize(*i);
        }
        let key = h.finish();
        if let Some((k, s, p)) = self.tint.borrow().as_ref() {
            if *k == key {
                return Some((s.clone(), p.clone()));
            }
        }
        let verts = self.verts(b);
        let mut out: Vec<Vec<[f32; 2]>> = vec![];
        let mut push = |poly: Vec<[f32; 2]>| {
            let v = match b.vp {
                Some(r) => clip_poly(r, &poly),
                None => poly,
            };
            if v.len() < 3 || v.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
                return;
            }
            let mut a = 0.0_f32;
            for i in 0..v.len() {
                let (p0, p1) = (v[i], v[(i + 1) % v.len()]);
                a += p0[0] * p1[1] - p1[0] * p0[1];
            }
            if a.abs() * 0.5 >= 0.4 {
                out.push(v);
            }
        };
        for i in sel {
            let Some(f) = b.ed.mesh.faces.get(*i) else { continue };
            let p: Vec<V3> = f.iter().map(|k| verts[*k]).collect();
            if self.occ(b, pr).is_some_and(|o| !o.face_mostly_visible(pr, &p)) {
                continue;
            }
            if let Some(poly) = pr.poly(&p) {
                if forge_geometry::polygon2d::is_convex(&poly) {
                    push(poly);
                } else {
                    for t in forge_geometry::polygon2d::triangulate(&poly) {
                        push(vec![poly[t[0]], poly[t[1]], poly[t[2]]]);
                    }
                }
            }
        }
        let (polys, paths) = (Rc::new(out), Rc::new(PathCache::default()));
        *self.tint.borrow_mut() = Some((key, polys.clone(), paths.clone()));
        Some((polys, paths))
    }

    /// The seen points projected once, and whether only picked ones are shown.
    pub(crate) fn points(&self, b: &Blender, pr: &Proj) -> &Points {
        self.points.get_or_init(|| {
            let (vis, _) = self.topo(b, pr);
            let verts = self.verts(b);
            let _s = super::bench::span("edit_points");
            let dense = vis.iter().filter(|v| **v).count() > DENSE_POINTS;
            let screen: Vec<[f32; 2]> = par_ranges(verts.len(), |r| r.map(|k| if vis[k] { pr.pt(verts[k]).unwrap_or([f32::NAN; 2]) } else { [f32::NAN; 2] }).collect());
            let shown = screen.iter().filter(|q: &&[f32; 2]| !q[0].is_nan()).count();
            Points { dense, shown, screen }
        })
    }

    /// Face mode in X-ray: a fixed point on every face, on screen (index of the face, position, ascending index).
    pub(crate) fn face_dots(&self, b: &Blender, pr: &Proj) -> &[(usize, [f32; 2])] {
        self.face_dots.get_or_init(|| {
            let verts = self.verts(b);
            let mut out = Vec::with_capacity(b.ed.mesh.faces.len());
            let mut p: Vec<V3> = Vec::with_capacity(8);
            for (i, f) in b.ed.mesh.faces.iter().enumerate() {
                p.clear();
                p.extend(f.iter().map(|k| verts[*k]));
                // The dot is a fixed point ON the face (worked out in the face's own plane, not from its
                // outline on screen), so it stays put on the face while the view orbits.
                let on_face = forge_geometry::polygon2d::interior_point_3d(&p).unwrap_or_else(|| mul(p.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / p.len().max(1) as f32));
                if let Some(s) = pr.pt(on_face) {
                    out.push((i, s));
                }
            }
            out
        })
    }
}

impl Blender {
    /// The overlay image for `key`, drawn by `paint` into a `w` x `h` canvas only when the key changed. The image it
    /// replaces is kept in `retired` until the window has dropped it (`take_retired_overlay_images`).
    pub(crate) fn overlay_image(&self, key: u64, w: u32, h: u32, paint: impl FnOnce(&mut forge_geometry::canvas::Canvas)) -> Option<std::sync::Arc<gpui::RenderImage>> {
        if let Some((k, img)) = self.ovc.image.borrow().as_ref() {
            if *k == key {
                return Some(img.clone());
            }
        }
        let _s = super::bench::span("edit_canvas");
        let mut cv = forge_geometry::canvas::Canvas::new(w, h);
        paint(&mut cv);
        // gpui paints premultiplied BGRA, which is what the canvas holds.
        let buf = image::RgbaImage::from_raw(cv.w, cv.h, cv.px)?;
        let img = std::sync::Arc::new(gpui::RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
        if let Some((_, old)) = self.ovc.image.borrow_mut().replace((key, img.clone())) {
            self.ovc.retired.borrow_mut().push(old);
        }
        Some(img)
    }

    /// Overlay images the window should drop now (called once per frame by `render`).
    pub(crate) fn take_retired_overlay_images(&self) -> Vec<std::sync::Arc<gpui::RenderImage>> {
        std::mem::take(&mut *self.ovc.retired.borrow_mut())
    }

    /// A hash of the selection and select mode, for caches that depend on what is picked.
    pub(crate) fn selection_key(&self) -> u64 {
        let sel = &self.ed.select;
        let mut h = Fp::new();
        h.usize(self.ed.mode as usize).usize(sel.verts.len());
        // Most points are not picked: blocks with nothing picked are skipped by one `any` (vectorised), the hash
        // sees the same indices in the same order as a plain walk.
        let mut base = 0;
        for blk in sel.verts.chunks(64) {
            if blk.iter().any(|on| *on) {
                for (j, on) in blk.iter().enumerate() {
                    if *on {
                        h.usize(base + j);
                    }
                }
            }
            base += blk.len();
        }
        h.usize(sel.edges.len());
        for (a, b) in &sel.edges {
            h.usize(*a).usize(*b);
        }
        h.usize(sel.faces.len());
        for f in &sel.faces {
            h.usize(*f);
        }
        h.finish()
    }

    /// Start of a frame build: from here to `end_frame` the edit mesh does not change, so its fingerprint is kept.
    pub(crate) fn begin_frame(&self) {
        self.ovc.mesh_fp.set(None);
        self.ovc.frame_open.set(true);
    }

    pub(crate) fn end_frame(&self) {
        self.ovc.frame_open.set(false);
        self.ovc.mesh_fp.set(None);
    }

    /// (points, faces) fingerprints of the edit mesh. Computed once per frame while a frame is being built; any
    /// other time (input handlers, picking) it is computed fresh, so a stale value can never be used after an edit.
    pub(crate) fn edit_mesh_fp(&self) -> (u64, u64) {
        if self.ovc.frame_open.get() {
            if let Some(fp) = self.ovc.mesh_fp.get() {
                return fp;
            }
        }
        let m = &self.ed.mesh;
        let fp = (forge_geometry::fast::points_key(&m.pos), forge_geometry::fast::faces_key(&m.faces));
        if self.ovc.frame_open.get() {
            self.ovc.mesh_fp.set(Some(fp));
        }
        fp
    }

    /// A fingerprint of everything the edit overlay's CPU work depends on.
    pub(crate) fn overlay_key(&self, pr: &Proj) -> u64 {
        let mut h = Fp::new();
        h.v3(pr.e).v3(pr.b.r).v3(pr.b.u).v3(pr.b.f).f32(pr.fp).f32(pr.cx).f32(pr.cy).bool(pr.ortho).f32(pr.dist);
        match self.vp {
            Some(r) => {
                for x in r {
                    h.f32(x);
                }
            }
            None => {
                h.u64(u64::MAX);
            }
        }
        h.bool(self.view.xray);
        // The object transform is affine, so where it sends the origin and the three unit points fixes it.
        for p in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            h.v3(self.cube_t(p));
        }
        let m = &self.ed.mesh;
        let (pk, fk) = self.edit_mesh_fp();
        h.u64(pk).u64(fk);
        h.usize(m.loose.len());
        for (a, c) in &m.loose {
            h.usize(*a).usize(*c);
        }
        h.finish()
    }

    /// The cached overlay data of the edit mesh in this view; built on the first call after anything changed.
    pub(crate) fn edit_overlay(&self, pr: &Proj) -> Rc<EditOverlay> {
        let t = Instant::now();
        let key = self.overlay_key(pr);
        self.ovc.prof.key_ms.ema(t.elapsed().as_secs_f32() * 1e3);
        if let Some(ov) = self.ovc.edit.borrow().as_ref() {
            if ov.key == key {
                return ov.clone();
            }
        }
        // The world points are needed by the occluder and by everything drawn after it: work them out once. The
        // occluder itself waits until something reads it (`EditOverlay::occ`).
        let verts = self.cube_world(&self.ed.mesh.pos);
        let ov = Rc::new(EditOverlay {
            key,
            occ: OnceCell::new(),
            verts: OnceCell::from(verts),
            topo: OnceCell::new(),
            segs: OnceCell::new(),
            wire: OnceCell::new(),
            edge_set: OnceCell::new(),
            face_dots: OnceCell::new(),
            points: OnceCell::new(),
            seg_paths: Rc::new(PathCache::default()),
            wire_paths: Rc::new(PathCache::default()),
            chosen: RefCell::new(None),
            tint: RefCell::new(None),
        });
        *self.ovc.edit.borrow_mut() = Some(ov.clone());
        ov
    }

    /// The orange outline of the selected object in solid view (see `silhouette_segments`), clipped to the viewport,
    /// with its path cache. Cached while the scene is just this one mesh (with other meshes, their state would have
    /// to be in the key).
    pub(crate) fn outline_segments(&self, pr: &Proj) -> (Segs, Rc<PathCache>) {
        let build = || {
            let _s = super::bench::span("outline");
            let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
            if let Some(segs) = self.outline_overlapped(pr, &verts) {
                return clip_segments(segs, self.vp);
            }
            let occ = self.occluder_scene(pr);
            clip_segments(super::occlude::silhouette_segments(pr, &verts, &self.ed.mesh.faces, Some(self.edit_mesh_fp().1), occ.as_deref()), self.vp)
        };
        if !self.others().is_empty() {
            return (build(), Rc::new(PathCache::default()));
        }
        let key = self.overlay_key(pr);
        if let Some((k, segs, paths)) = self.ovc.outline.borrow().as_ref() {
            if *k == key {
                return (segs.clone(), paths.clone());
            }
        }
        let (segs, paths) = (build(), Rc::new(PathCache::default()));
        *self.ovc.outline.borrow_mut() = Some((key, segs.clone(), paths.clone()));
        (segs, paths)
    }
}
