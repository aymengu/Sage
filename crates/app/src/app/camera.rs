//! Viewport camera helpers and projection.

use crate::prelude::*;

impl Blender {
    // ── scene math ──
    pub(crate) fn cube_t(&self, a: V3) -> V3 {
        let s = [a[0] * self.cube_scl()[0], a[1] * self.cube_scl()[1], a[2] * self.cube_scl()[2]];
        add(rotv(s, self.cube_rot()), self.obj_pos(self.mesh_slot))
    }

    pub(crate) fn cam_orient(&self) -> (f32, f32, f32) {
        let p = self.cam_pos();
        let d = dot(p, p).sqrt().max(1e-3);
        (p[0].atan2(-p[1]), (p[2] / d).asin(), d)
    }

    pub(crate) fn proj(&self, r: R4) -> Proj {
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

    pub(crate) fn unproject(&self, r: R4, p: [f32; 2]) -> Option<V3> {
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

    /// Outward unit normals of the edit mesh's faces for the world-space vertices `verts`, from the
    /// winding of the faces (`forge_geometry::normals`). This used to flip a normal that pointed toward the
    /// middle of the mesh, which is wrong on every concave shape (an extruded column, an L, steps): walls
    /// got culled although they faced the camera and edges behind solid faces were drawn.
    pub(crate) fn world_normals(&self, verts: &[V3]) -> Vec<V3> {
        forge_geometry::normals::outward_face_normals(verts, &self.ed.mesh.faces)
    }

    pub(crate) fn frame_selected(&mut self) {
        self.view.t = self.sel.map(|i| self.obj_pos(i)).unwrap_or([0.0; 3]);
        self.view.zoom = if self.sel.is_some() { 2.9 } else { 1.0 };
    }

    pub(crate) fn snap_view(&mut self, d: V3) {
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

    pub(crate) fn toggle_cam(&mut self) {
        self.view.cam = !self.view.cam;
        self.view.ortho = false;
    }
}
