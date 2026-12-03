//! Hidden-edge removal for the overlay in solid and material view, like Blender: an edge, a vertex or a
//! face dot that lies behind a solid face is not drawn (X-ray and wireframe show everything).
//!
//! The faces of the edit mesh are drawn into a small CPU depth buffer (`forge_geometry::raster`) and every
//! overlay element is tested against it. Cost is one pass over the faces per frame, fine for a cage.

use crate::prelude::*;
use forge_geometry::raster::DepthBuffer;
use forge_geometry::{polygon2d, EditMesh};

/// How far in front of / behind the stored depth still counts as "on the face" (relative to the depth). Tiny
/// on purpose: the depth buffer adds the face's own slope on top (`DepthBuffer::visible`), and nested insets
/// sit closer together than the old 0.4 % so their edges used to show through the level in front.
const BIAS: f32 = 0.0005;

pub(crate) struct Occluder {
    buf: DepthBuffer,
}

fn nearness(pr: &Proj, z: f32) -> f32 {
    if pr.ortho { -z } else { 1.0 / z }
}

/// The view-space polygon cut at the near plane (a perspective view only).
fn clip_near(pr: &Proj, qs: &[V3]) -> Vec<V3> {
    if pr.ortho {
        return qs.to_vec();
    }
    let mut out = vec![];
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
    out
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

    /// The parts of the edge `a`-`b` that are not hidden, as screen segments `[x0, y0, x1, y1]`.
    pub(crate) fn segments(&self, pr: &Proj, a: V3, b: V3) -> Vec<[f32; 4]> {
        let (mut qa, mut qb) = (pr.q(a), pr.q(b));
        if !pr.ortho {
            if qa[2] < NR && qb[2] < NR {
                return vec![];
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
            return vec![];
        }
        // Nearness is linear along a projected line, so sample it linearly in screen space.
        let steps = ((len / 2.0).ceil() as usize).clamp(1, 600);
        let at = |i: usize| {
            let t = i as f32 / steps as f32;
            ([sa[0] + (sb[0] - sa[0]) * t, sa[1] + (sb[1] - sa[1]) * t], na + (nb - na) * t)
        };
        let mut out = vec![];
        let mut run: Option<usize> = None;
        for i in 0..=steps {
            let (s, n) = at(i);
            let vis = self.buf.visible(s[0], s[1], n, Self::bias(n));
            match (vis, run) {
                (true, None) => run = Some(i),
                (false, Some(j)) => {
                    out.push((j, i - 1));
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(j) = run {
            out.push((j, steps));
        }
        out.into_iter()
            .map(|(i, j)| {
                let (p, q) = (at(i).0, at(j).0);
                [p[0], p[1], q[0], q[1]]
            })
            .collect()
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

impl Blender {
    /// The depth buffer for `mesh` in the current view, or `None` when everything should show (X-ray,
    /// wireframe, no viewport yet).
    pub(crate) fn occluder_of(&self, pr: &Proj, mesh: &EditMesh) -> Option<Occluder> {
        if self.view.xray || self.view.shading == 0 {
            return None;
        }
        let r = self.vp?;
        let verts: Vec<V3> = mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
        let cell = (r[2].max(r[3]) / 900.0).max(1.0);
        let mut buf = DepthBuffer::new(r[0], r[1], r[2], r[3], cell);
        for f in &mesh.faces {
            if f.len() < 3 || f.iter().any(|k| *k >= verts.len()) {
                continue;
            }
            let qs = clip_near(pr, &f.iter().map(|k| pr.q(verts[*k])).collect::<Vec<_>>());
            if qs.len() < 3 {
                continue;
            }
            let pts: Vec<[f32; 2]> = qs.iter().map(|q| pr.s(*q)).collect();
            let ns: Vec<f32> = qs.iter().map(|q| nearness(pr, q[2])).collect();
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
        Some(Occluder { buf })
    }

    /// The occluder for the edit mesh being shown.
    pub(crate) fn occluder(&self, pr: &Proj) -> Option<Occluder> {
        self.occluder_of(pr, &self.ed.mesh)
    }
}
