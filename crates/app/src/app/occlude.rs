//! Hidden-edge removal for the overlay in solid and material view, like Blender: an edge, a vertex or a
//! face dot that lies behind a solid face is not drawn (only X-ray shows everything).
//!
//! The faces of the edit mesh are drawn into a small CPU depth buffer (`forge_geometry::raster`) and every
//! overlay element is tested against it. Cost is one pass over the faces per frame, fine for a cage.

use std::rc::Rc;
use crate::prelude::*;
use forge_geometry::raster::{for_visible_runs, DepthBuffer};
use forge_geometry::glam::Vec3;
use forge_geometry::{polygon2d, EditMesh};
use forge_render::{GpuMesh, ScreenView};

/// How far in front of / behind the stored depth still counts as "on the face" (relative to the depth).
const BIAS: f32 = 0.004;

pub(crate) struct Occluder {
    buf: DepthBuffer,
}

fn nearness(pr: &Proj, z: f32) -> f32 {
    if pr.ortho { -z } else { 1.0 / z }
}

/// The view-space polygon cut at the near plane (a perspective view only), written into `out`.
fn clip_near_into(pr: &Proj, qs: &[V3], out: &mut Vec<V3>) {
    out.clear();
    if pr.ortho {
        out.extend_from_slice(qs);
        return;
    }
    for i in 0..qs.len() {
        let (a, b) = (qs[i], qs[(i + 1) % qs.len()]);
        let (ia, ib) = (pr.ok(a), pr.ok(b));
        if ia {
            out.push(a);
        }
        if ia != ib {
            let k = (NR - a[2]) / (b[2] - a[2]);
            out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, NR]);
        }
    }
}

impl Occluder {
    fn bias(n: f32) -> f32 {
        n.abs() * BIAS + 1e-6
    }

    /// Is the world-space point in front of everything drawn at its pixel?
    pub(crate) fn point_visible(&self, pr: &Proj, p: V3) -> bool {
        let q = pr.q(p);
        if !pr.ok(q) {
            return false;
        }
        let (s, n) = (pr.s(q), nearness(pr, q[2]));
        self.buf.visible(s[0], s[1], n, Self::bias(n))
    }

    /// The parts of the edge `a`-`b` that are not hidden, as screen segments `[x0, y0, x1, y1]`, appended to `out`
    /// (no allocation for an edge up to 128 samples long).
    pub(crate) fn segments_into(&self, pr: &Proj, a: V3, b: V3, out: &mut Vec<[f32; 4]>) {
        let (mut qa, mut qb) = (pr.q(a), pr.q(b));
        if !pr.ortho {
            if qa[2] < NR && qb[2] < NR {
                return;
            }
            let cut = |p: V3, o: V3| {
                let k = (NR - p[2]) / (o[2] - p[2]);
                [p[0] + (o[0] - p[0]) * k, p[1] + (o[1] - p[1]) * k, NR]
            };
            if qa[2] < NR {
                qa = cut(qa, qb);
            } else if qb[2] < NR {
                qb = cut(qb, qa);
            }
        }
        let (sa, sb) = (pr.s(qa), pr.s(qb));
        let (na, nb) = (nearness(pr, qa[2]), nearness(pr, qb[2]));
        let len = (sb[0] - sa[0]).hypot(sb[1] - sa[1]);
        if !len.is_finite() {
            return;
        }
        // Nearness is linear along a projected line, so sample it linearly in screen space.
        let steps = ((len / 2.0).ceil() as usize).clamp(1, 600);
        let at = |i: usize| {
            let t = i as f32 / steps as f32;
            ([sa[0] + (sb[0] - sa[0]) * t, sa[1] + (sb[1] - sa[1]) * t], na + (nb - na) * t)
        };
        let sample = |i: usize| {
            let (s, n) = at(i);
            self.buf.visible(s[0], s[1], n, Self::bias(n))
        };
        // Depth noise must not chop an edge into dashes or leave specks: single gaps are bridged, lone
        // visible samples dropped. Each run is stretched half a step so it reaches its neighbour / vertex.
        let half = 0.5 / steps as f32;
        let mut emit = |i: usize, j: usize| {
            let t0 = (i as f32 / steps as f32 - half).max(0.0);
            let t1 = (j as f32 / steps as f32 + half).min(1.0);
            let pt = |t: f32| [sa[0] + (sb[0] - sa[0]) * t, sa[1] + (sb[1] - sa[1]) * t];
            let (p, q) = (pt(t0), pt(t1));
            out.push([p[0], p[1], q[0], q[1]]);
        };
        const STACK: usize = 128;
        if steps < STACK {
            let mut vis = [false; STACK];
            for (i, v) in vis.iter_mut().enumerate().take(steps + 1) {
                *v = sample(i);
            }
            for_visible_runs(&vis[..=steps], &mut emit);
        } else {
            let vis: Vec<bool> = (0..=steps).map(sample).collect();
            for_visible_runs(&vis, &mut emit);
        }
    }

    /// True when most of a face can be seen: its middle and its corners pulled a little toward the middle.
    pub(crate) fn face_mostly_visible(&self, pr: &Proj, face: &[V3]) -> bool {
        if face.is_empty() {
            return false;
        }
        let cen = mul(face.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / face.len() as f32);
        let mut seen = self.point_visible(pr, cen) as usize;
        for p in face {
            seen += self.point_visible(pr, add(mul(*p, 0.75), mul(cen, 0.25))) as usize;
        }
        seen * 2 > face.len() + 1
    }
}

/// Draw `faces` (indices into the world-space `verts`) into the depth buffer.
fn fill_faces(buf: &mut DepthBuffer, pr: &Proj, verts: &[V3], faces: &[Vec<usize>]) {
    // Every vertex is projected ONCE (a face corner used to be projected once per face that shares it) and the
    // faces are filled on several threads (`raster::fill_projected`). Faces with a corner behind the near plane
    // come back and are cut here.
    let project = |p: &V3| -> [f32; 3] {
        let q = pr.q(*p);
        if pr.ok(q) {
            let s = pr.s(q);
            [s[0], s[1], nearness(pr, q[2])]
        } else {
            [f32::NAN, 0.0, 0.0]
        }
    };
    // The projection is independent per vertex, so on a dense mesh it is split over threads too (it was a serial
    // pass of one to two million vertices in front of the threaded fill). Same values, same order.
    const PAR_MIN: usize = 50_000;
    let mut sv: Vec<[f32; 3]> = vec![[0.0; 3]; verts.len()];
    let threads = if verts.len() < PAR_MIN { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8) };
    if threads <= 1 {
        for (o, p) in sv.iter_mut().zip(verts) {
            *o = project(p);
        }
    } else {
        let per = verts.len().div_ceil(threads);
        let project = &project;
        std::thread::scope(|sc| {
            for (out, inp) in sv.chunks_mut(per).zip(verts.chunks(per)) {
                sc.spawn(move || {
                    for (o, p) in out.iter_mut().zip(inp) {
                        *o = project(p);
                    }
                });
            }
        });
    }
    let skipped = forge_geometry::raster::fill_projected(buf, &sv, faces);
    if skipped.is_empty() {
        return;
    }
    let mut qs: Vec<V3> = Vec::with_capacity(8);
    let mut cut: Vec<V3> = Vec::with_capacity(8);
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(8);
    let mut ns: Vec<f32> = Vec::with_capacity(8);
    for k in skipped {
        let f = &faces[k];
        qs.clear();
        qs.extend(f.iter().map(|k| pr.q(verts[*k])));
        clip_near_into(pr, &qs, &mut cut);
        let poly: &[V3] = &cut;
        if poly.len() < 3 {
            continue;
        }
        pts.clear();
        pts.extend(poly.iter().map(|q| pr.s(*q)));
        ns.clear();
        ns.extend(poly.iter().map(|q| nearness(pr, q[2])));
        let corner = |i: usize| [pts[i][0], pts[i][1], ns[i]];
        if pts.len() == 3 || polygon2d::is_convex(&pts) {
            for i in 1..pts.len() - 1 {
                buf.triangle(corner(0), corner(i), corner(i + 1));
            }
        } else {
            for t in polygon2d::triangulate(&pts) {
                buf.triangle(corner(t[0]), corner(t[1]), corner(t[2]));
            }
        }
    }
}

/// The outline of a shaded object, like Blender's selection outline: the edges where the surface turns away
/// from the camera (a front-facing face next to a back-facing one) and open borders, as screen segments.
/// `verts` are world points. With an occluder, only the parts not behind a face are kept.
/// `faces_key` is `fast::faces_key(faces)` when the caller already has it (the edit mesh's, once per frame); `None` hashes here.
pub(crate) fn silhouette_segments(pr: &Proj, verts: &[V3], faces: &[Vec<usize>], faces_key: Option<u64>, occ: Option<&Occluder>) -> Vec<[f32; 4]> {
    let edges = silhouette_edge_list(pr, verts, faces, faces_key);
    segments_of_edges(pr, verts, &edges, occ)
}

/// The silhouette edges (vertex index pairs) seen from the view, before any hidden-line test. Does not depend on an occluder.
pub(crate) fn silhouette_edge_list(pr: &Proj, verts: &[V3], faces: &[Vec<usize>], faces_key: Option<u64>) -> Vec<(usize, usize)> {
    // Normals and centres are cached per mesh (an orbit frame is one flat pass); same flags as computing them here.
    let eye = if pr.ortho { forge_geometry::normals::Eye::Dir(pr.b.ph) } else { forge_geometry::normals::Eye::Point(pr.e) };
    forge_geometry::normals::outline_edges_cached_fk(verts, faces, eye, faces_key)
}

/// Screen segments of the silhouette edges; with an occluder only the parts not behind a face are kept.
pub(crate) fn segments_of_edges(pr: &Proj, verts: &[V3], edges: &[(usize, usize)], occ: Option<&Occluder>) -> Vec<[f32; 4]> {
    let mut out = vec![];
    for &(a, b) in edges {
        match occ {
            Some(o) => o.segments_into(pr, verts[a], verts[b], &mut out),
            None => out.extend(pr.line(verts[a], verts[b])),
        }
    }
    out
}

impl Blender {
    /// The key `occluder_scene` keeps its depth buffer under: everything the fill reads: the view, the edit mesh
    /// (`overlay_key`) and each other visible mesh (its cache serial + transform probe, `gpu_geometry`; a mesh
    /// changed in the document gets a new one).
    fn occluder_scene_key(&self, pr: &Proj) -> u64 {
        let mut h = forge_geometry::fast::Fp::new();
        h.u64(self.overlay_key(pr)).bool(self.visible(self.mesh_slot));
        for i in self.others() {
            match self.gpu_geometry(i) {
                Some((id, key)) => {
                    h.u64(id.0 as u64);
                    for w in key {
                        h.u64(w as u64);
                    }
                }
                None => {
                    h.u64(u64::MAX);
                }
            }
        }
        h.finish()
    }

    /// The Object Mode outline of a lone mesh when its depth buffer has to be built this frame: the depth fill
    /// (several threads inside) runs on a helper thread while this thread finds the silhouette edges (normals + edge
    /// table, which keep their caches in this thread), so the two no longer add up. Same buffer, same edges, same
    /// segments as the sequential path. `None` when that does not apply (X-ray, other meshes, hidden mesh, buffer
    /// already cached): the caller takes the plain path.
    pub(crate) fn outline_overlapped(&self, pr: &Proj, verts: &[V3]) -> Option<Vec<[f32; 4]>> {
        if self.view.xray || !self.others().is_empty() || !self.visible(self.mesh_slot) {
            return None;
        }
        let r = self.vp?;
        let key = self.occluder_scene_key(pr);
        if self.ovc.scene_occ.borrow().as_ref().is_some_and(|(k, _)| *k == key) {
            return None;
        }
        let faces = &self.ed.mesh.faces;
        let fk = self.edit_mesh_fp().1;
        let cell = (r[2].max(r[3]) / 900.0).max(1.0);
        // Timed as one stage: it holds the fill and the edge search that ran beside it.
        let _s = super::bench::span("occluder_scene");
        let (edges, occ) = std::thread::scope(|s| {
            let fill = s.spawn(move || {
                let mut buf = DepthBuffer::new(r[0], r[1], r[2], r[3], cell);
                fill_faces(&mut buf, pr, verts, faces);
                Occluder { buf }
            });
            let edges = silhouette_edge_list(pr, verts, faces, Some(fk));
            (edges, fill.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        });
        let occ = Rc::new(occ);
        *self.ovc.scene_occ.borrow_mut() = Some((key, occ.clone()));
        Some(segments_of_edges(pr, verts, &edges, Some(&occ)))
    }

    /// The depth buffer of EVERY visible mesh (the edited one from its working copy, the others from the
    /// document), so one object hides the outline of another behind it. `None` in X-ray.
    pub(crate) fn occluder_scene(&self, pr: &Proj) -> Option<Rc<Occluder>> {
        if self.view.xray {
            return None;
        }
        self.vp?;
        let key = self.occluder_scene_key(pr);
        if let Some((k, o)) = self.ovc.scene_occ.borrow().as_ref() {
            if *k == key {
                return Some(o.clone());
            }
        }
        let occ = Rc::new(self.occluder_scene_gpu(pr).or_else(|| self.build_occluder_scene(pr))?);
        *self.ovc.scene_occ.borrow_mut() = Some((key, occ.clone()));
        Some(occ)
    }

    fn build_occluder_scene(&self, pr: &Proj) -> Option<Occluder> {
        let _s = super::bench::span("occluder_scene");
        let r = self.vp?;
        let cell = (r[2].max(r[3]) / 900.0).max(1.0);
        let mut buf = DepthBuffer::new(r[0], r[1], r[2], r[3], cell);
        if self.visible(self.mesh_slot) {
            let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
            fill_faces(&mut buf, pr, &verts, &self.ed.mesh.faces);
        }
        for i in self.others() {
            if let Some(wm) = self.world_mesh(i) {
                fill_faces(&mut buf, pr, &wm.verts, &wm.faces);
            }
        }
        Some(Occluder { buf })
    }

    /// The depth buffer for `mesh` in the current view, or `None` when everything should show (X-ray,
    /// no viewport yet).
    pub(crate) fn occluder_of(&self, pr: &Proj, mesh: &EditMesh) -> Option<Occluder> {
        if self.view.xray || self.vp.is_none() {
            return None;
        }
        self.occluder_from(pr, &self.cube_world(&mesh.pos), &mesh.faces)
    }

    /// The same depth buffer as `occluder_from`, but rasterised by the GPU (`Renderer::render_depth` of the edit mesh
    /// already uploaded for the solid) and read back, so a mesh of millions of faces costs a draw call instead of the
    /// CPU fill. Only with GPU Edit Wire on. `None` = use the CPU fill (X-ray, GPU or its copy of the mesh missing or
    /// out of date, or a viewport too large for one buffer).
    pub(crate) fn occluder_gpu(&self, pr: &Proj) -> Option<Occluder> {
        if self.view.xray || !self.gpu_wire_wanted() {
            return None;
        }
        let mesh = self.gpu_edit_mesh()?;
        let _s = super::bench::span("occluder_edit_gpu");
        self.gpu_depth_occluder(pr, &[mesh])
    }

    /// The same for the whole scene (what `occluder_scene` fills on the CPU): the edit mesh and every other visible mesh,
    /// drawn by `Renderer::render_depth`, for Object Mode region select. Only with GPU Edit Wire on, and only while the GPU
    /// holds each of those meshes as it is NOW (else `None` and the caller fills on the CPU). Imported models are not
    /// part of it, as on the CPU.
    pub(crate) fn occluder_scene_gpu(&self, pr: &Proj) -> Option<Occluder> {
        if self.view.xray || self.gv("gpu_wire", 0.0) <= 0.5 || !self.gpu.on || self.gpu.patch_on {
            return None;
        }
        let mut meshes: Vec<&GpuMesh> = vec![];
        if self.visible(self.mesh_slot) {
            meshes.push(self.gpu_edit_mesh()?);
        }
        for i in self.others() {
            let (id, key) = self.gpu_geometry(i)?;
            let (have, mesh) = self.gpu.others_gpu_entry(id)?;
            if *have != key {
                return None;
            }
            meshes.push(mesh);
        }
        let _s = super::bench::span("occluder_scene_gpu");
        self.gpu_depth_occluder(pr, &meshes)
    }

    /// Draws `meshes` depth-only at one pixel per buffer cell (so cell (i, j) is the same square of the screen as on the CPU)
    /// and reads it back as a depth buffer. `None` when the device cannot do it or the buffer would be too big.
    fn gpu_depth_occluder(&self, pr: &Proj, meshes: &[&GpuMesh]) -> Option<Occluder> {
        let r = self.vp?;
        let renderer = self.gpu.renderer.as_ref()?;
        if !renderer.can_render_depth() {
            return None;
        }
        let cell = (r[2].max(r[3]) / 900.0).max(1.0);
        let (cw, ch) = (((r[2] / cell).ceil().max(1.0)) as usize, ((r[3] / cell).ceil().max(1.0)) as usize);
        if cw > 4096 || ch > 4096 {
            return None;
        }
        let v3 = |a: V3| Vec3::new(a[0], a[1], a[2]);
        let view = ScreenView {
            eye: v3(pr.e),
            right: v3(pr.b.r),
            up: v3(pr.b.u),
            forward: v3(pr.b.f),
            focal_px: pr.fp / cell,
            center_px: [(pr.cx - r[0]) / cell, (pr.cy - r[1]) / cell],
            ortho: pr.ortho,
            dist: pr.dist,
            near: NR,
            far: 1000.0,
        };
        let depth = renderer.render_depth(meshes, &view, cw as u32, ch as u32);
        let near: Vec<f32> = depth.iter().map(|&d| view.nearness_from_depth(d)).collect();
        Some(Occluder { buf: DepthBuffer::from_nearness(r[0], r[1], cell, cw, ch, near)? })
    }

    /// `occluder_of` with the mesh's world points already worked out by the caller.
    pub(crate) fn occluder_from(&self, pr: &Proj, verts: &[V3], faces: &[Vec<usize>]) -> Option<Occluder> {
        if self.view.xray {
            return None;
        }
        let r = self.vp?;
        let _s = super::bench::span("occluder_edit");
        let cell = (r[2].max(r[3]) / 900.0).max(1.0);
        let mut buf = DepthBuffer::new(r[0], r[1], r[2], r[3], cell);
        fill_faces(&mut buf, pr, verts, faces);
        Some(Occluder { buf })
    }
}
