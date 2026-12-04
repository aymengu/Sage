//! Viewport camera helpers and projection.

use crate::prelude::*;

impl Blender {
    // ── scene math ──
    pub(crate) fn cube_t(&self, a: V3) -> V3 {
        self.slot_xf(self.mesh_slot).apply(a)
    }

    /// `cube_t` for many points. `cube_t` looks the object's pose up in the document every call (keyframes, parent
    /// chain, quaternion to euler), which is far more work than moving a point: on a big mesh always use this.
    pub(crate) fn cube_world(&self, pts: &[V3]) -> Vec<V3> {
        self.slot_xf(self.mesh_slot).apply_all(pts)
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

    /// Where the ray through screen point `p` first hits the surface of a visible mesh (the working copy of the
    /// active mesh and every other visible mesh, all faces, nearest wins, so it also works from behind and in
    /// X-ray). `None` when it hits nothing.
    pub(crate) fn surface_hit(&self, r: R4, p: [f32; 2]) -> Option<V3> {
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
        let mut best: Option<f32> = None;
        let mut test = |verts: &[V3], faces: &[Vec<usize>]| {
            for f in faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|k| *k < verts.len())) {
                for k in 1..f.len() - 1 {
                    if let Some(t) = ray_triangle(o, d, verts[f[0]], verts[f[k]], verts[f[k + 1]]) {
                        if best.is_none_or(|b| t < b) {
                            best = Some(t);
                        }
                    }
                }
            }
        };
        for i in 0..self.nslots() {
            if !self.visible(i) || !self.is_mesh(i) {
                continue;
            }
            if i == self.mesh_slot {
                let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
                test(&verts, &self.ed.mesh.faces);
            } else if let Some(wm) = self.world_mesh(i) {
                test(&wm.verts, &wm.faces);
            }
        }
        best.map(|t| [0, 1, 2].map(|i| o[i] + d[i] * t))
    }

    /// Where the 3D cursor goes for a press / drag at `p`: on the surface of the mesh under the mouse, otherwise
    /// on the ground plane.
    pub(crate) fn cursor_target(&self, r: R4, p: [f32; 2]) -> Option<V3> {
        self.surface_hit(r, p).or_else(|| self.unproject(r, p))
    }

    /// Outward unit normals of the edit mesh's faces for the world-space vertices `verts`, from the
    /// winding of the faces (`forge_geometry::normals`). This used to flip a normal that pointed toward the
    /// middle of the mesh, which is wrong on every concave shape (an extruded column, an L, steps): walls
    /// got culled although they faced the camera and edges behind solid faces were drawn.
    pub(crate) fn world_normals(&self, verts: &[V3]) -> Vec<V3> {
        forge_geometry::normals::outward_face_normals(verts, &self.ed.mesh.faces)
    }

    /// `.` / View > Frame Selected / mouse 4: in Edit Mode with something picked, centre on the picked points and zoom
    /// so they fit (a lone point gets the zoom of a half-unit shape); otherwise centre on the selected object.
    pub(crate) fn frame_selected(&mut self) {
        if let Some((c, r)) = self.edit_selection_bounds() {
            self.view.t = c;
            self.view.zoom = (2.9 / r.max(0.5)).clamp(0.05, 80.0);
            return;
        }
        self.view.t = self.sel.map(|i| self.obj_wpos(i)).unwrap_or([0.0; 3]);
        self.view.zoom = if self.sel.is_some() { 2.9 } else { 1.0 };
    }

    /// Centre and radius (world space) of everything picked in Edit Mode: picked points plus the corners of picked
    /// edges and faces. None when not editing or nothing is picked.
    fn edit_selection_bounds(&self) -> Option<(V3, f32)> {
        if !self.editing() {
            return None;
        }
        let (s, m) = (&self.ed.select, &self.ed.mesh);
        let mut on = vec![false; m.pos.len()];
        let mut mark = |v: usize| {
            if let Some(f) = on.get_mut(v) {
                *f = true;
            }
        };
        for (v, p) in s.verts.iter().enumerate() {
            if *p {
                mark(v);
            }
        }
        for (a, b) in &s.edges {
            mark(*a);
            mark(*b);
        }
        for f in &s.faces {
            for v in m.faces.get(*f).into_iter().flatten() {
                mark(*v);
            }
        }
        let world = self.proj.doc().pose_at(self.objs[self.mesh_slot], self.frame).map_or(Mat4::IDENTITY, |t| t.matrix());
        let pts: Vec<V3> = on.iter().enumerate().filter(|(_, p)| **p).map(|(v, _)| world.transform_point3(Vec3::from(m.pos[v])).to_array()).filter(|p| p.iter().all(|c| c.is_finite())).collect();
        if pts.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &pts {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let r = pts.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt()).fold(0.0, f32::max);
        Some((c, r))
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

/// Moller-Trumbore: the distance along `d` (not normalised) from `o` to triangle `a b c`, when the ray hits it in front of `o`.
fn ray_triangle(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let cross = |u: V3, v: V3| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let (e1, e2) = (sub(b, a), sub(c, a));
    let h = cross(d, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, h) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 1e-6).then_some(t)
}
