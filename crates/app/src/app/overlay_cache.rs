//! Per-view cache of the CPU work behind the edit overlay and the Object Mode outline.
//!
//! Building the occluder (every face drawn into a depth buffer), working out which edges and points are
//! seen, and clipping every edge against the depth buffer cost time in proportion to the face count. All of
//! it used to run again on every mouse move, although a hover changes nothing it depends on. The result is
//! now kept under a fingerprint of everything it depends on (view, viewport, X-ray, object transform and the
//! whole edit mesh), so only a real change pays for it. Not saved, not shared: one entry, rebuilt on a miss.

use super::occlude::Occluder;
use crate::prelude::*;
use forge_geometry::fast::{FastSet, Fp};
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

/// What the overlay needs from the edit mesh for one view.
pub(crate) struct EditOverlay {
    key: u64,
    /// The depth buffer of the edit mesh (`None` in X-ray, or before the viewport is known).
    pub(crate) occ: Option<Occluder>,
    topo: OnceCell<(Vec<bool>, Vec<(usize, usize)>)>,
    segs: OnceCell<Vec<[f32; 4]>>,
    edge_set: OnceCell<FastSet<(usize, usize)>>,
    face_dots: OnceCell<Vec<(usize, [f32; 2])>>,
}

/// The two cache slots on `Blender`.
#[derive(Default)]
pub(crate) struct OverlayCache {
    edit: RefCell<Option<Rc<EditOverlay>>>,
    outline: RefCell<Option<(u64, Rc<Vec<[f32; 4]>>)>>,
}

impl EditOverlay {
    /// The visible points (flag per point) and visible edges, as `edit_topo_with` finds them.
    pub(crate) fn topo(&self, b: &Blender, pr: &Proj) -> &(Vec<bool>, Vec<(usize, usize)>) {
        self.topo.get_or_init(|| b.edit_topo_with(pr, self.occ.as_ref()))
    }

    /// The visible edges as unordered `(low, high)` pairs.
    pub(crate) fn edge_set(&self, b: &Blender, pr: &Proj) -> &FastSet<(usize, usize)> {
        self.edge_set.get_or_init(|| self.topo(b, pr).1.iter().map(|(x, y)| (*x.min(y), *x.max(y))).collect())
    }

    /// Screen segments of every visible edge, hidden parts cut away. On a dense mesh (`DENSE_EDGES`) the edges
    /// too short to see are left out, and edges outside the viewport always are.
    pub(crate) fn segs(&self, b: &Blender, pr: &Proj) -> &[[f32; 4]] {
        self.segs.get_or_init(|| {
            let edges = &self.topo(b, pr).1;
            let verts: Vec<V3> = b.ed.mesh.pos.iter().map(|q| b.cube_t(*q)).collect();
            let dense = edges.len() > DENSE_EDGES;
            let mut out: Vec<[f32; 4]> = Vec::with_capacity(edges.len());
            for (a, c) in edges {
                let Some(l) = pr.line(verts[*a], verts[*c]) else { continue };
                if let Some(r) = b.vp {
                    // Wholly beyond one side of the viewport: nothing of it could show.
                    if (l[0] < r[0] && l[2] < r[0]) || (l[0] > r[0] + r[2] && l[2] > r[0] + r[2]) || (l[1] < r[1] && l[3] < r[1]) || (l[1] > r[1] + r[3] && l[3] > r[1] + r[3]) {
                        continue;
                    }
                }
                if dense && (l[2] - l[0]).hypot(l[3] - l[1]) < DENSE_MIN_EDGE_PX {
                    continue;
                }
                match &self.occ {
                    Some(o) => o.segments_into(pr, verts[*a], verts[*c], &mut out),
                    None => out.push(l),
                }
            }
            out
        })
    }

    /// Face mode in X-ray: a fixed point on every face, on screen (index of the face, position).
    pub(crate) fn face_dots(&self, b: &Blender, pr: &Proj) -> &[(usize, [f32; 2])] {
        self.face_dots.get_or_init(|| {
            let verts: Vec<V3> = b.ed.mesh.pos.iter().map(|q| b.cube_t(*q)).collect();
            let mut out = Vec::with_capacity(b.ed.mesh.faces.len());
            for (i, f) in b.ed.mesh.faces.iter().enumerate() {
                let p: Vec<V3> = f.iter().map(|k| verts[*k]).collect();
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
    /// A fingerprint of everything the edit overlay's CPU work depends on.
    fn overlay_key(&self, pr: &Proj) -> u64 {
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
        h.usize(m.pos.len());
        for p in &m.pos {
            h.v3(*p);
        }
        h.usize(m.faces.len());
        for f in &m.faces {
            h.usize(f.len());
            for k in f {
                h.usize(*k);
            }
        }
        h.usize(m.loose.len());
        for (a, c) in &m.loose {
            h.usize(*a).usize(*c);
        }
        h.finish()
    }

    /// The cached overlay data of the edit mesh in this view; built on the first call after anything changed.
    pub(crate) fn edit_overlay(&self, pr: &Proj) -> Rc<EditOverlay> {
        let key = self.overlay_key(pr);
        if let Some(ov) = self.ovc.edit.borrow().as_ref() {
            if ov.key == key {
                return ov.clone();
            }
        }
        let ov = Rc::new(EditOverlay { key, occ: self.occluder_of(pr, &self.ed.mesh), topo: OnceCell::new(), segs: OnceCell::new(), edge_set: OnceCell::new(), face_dots: OnceCell::new() });
        *self.ovc.edit.borrow_mut() = Some(ov.clone());
        ov
    }

    /// The orange outline of the selected object in solid view (see `silhouette_segments`). Cached while the
    /// scene is just this one mesh (with other meshes, their state would have to be in the key).
    pub(crate) fn outline_segments(&self, pr: &Proj) -> Rc<Vec<[f32; 4]>> {
        let build = || {
            let verts: Vec<V3> = self.ed.mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
            let occ = self.occluder_scene(pr);
            Rc::new(super::occlude::silhouette_segments(pr, &verts, &self.ed.mesh.faces, occ.as_ref()))
        };
        if !self.others().is_empty() {
            return build();
        }
        let key = self.overlay_key(pr);
        if let Some((k, segs)) = self.ovc.outline.borrow().as_ref() {
            if *k == key {
                return segs.clone();
            }
        }
        let segs = build();
        *self.ovc.outline.borrow_mut() = Some((key, segs.clone()));
        segs
    }
}
