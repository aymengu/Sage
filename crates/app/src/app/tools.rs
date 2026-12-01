//! Picking, edit-mode selection, G/R/S modal transforms, sculpting, gizmo.

use crate::prelude::*;

impl Blender {
    pub(crate) fn pick(&self, r: R4, p: [f32; 2]) -> Option<usize> {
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
    pub(crate) fn edit_topo(&self, pr: &Proj) -> (Vec<bool>, Vec<(usize, usize)>) {
        let verts: Vec<V3> = self.cv.iter().map(|q| self.cube_t(*q)).collect();
        let mut vis = vec![false; self.cv.len()];
        let wn = self.world_normals(&verts);
        let mut seen = HashSet::new();
        let mut edges = vec![];
        for (i, f) in self.cf.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 1.0 / f.len().max(1) as f32);
            let n = wn[i];
            let front = if pr.ortho { dot(n, pr.b.ph) > 0.0 } else { dot(n, sub(pr.e, cen)) > 0.0 };
            if !(front || self.view.xray) {
                continue;
            }
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                vis[a] = true;
                if seen.insert((a.min(b), a.max(b))) {
                    edges.push((a, b));
                }
            }
        }
        (vis, edges)
    }

    pub(crate) fn edit_click(&mut self, r: R4, pt: [f32; 2], shift: bool) {
        let pr = self.proj(r);
        let (vis, _) = self.edit_topo(&pr);
        let mut best: Option<(usize, f32)> = None;
        for k in 0..self.cv.len() {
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
                    self.evs = vec![false; self.cv.len()];
                    self.evs[k] = true;
                }
            }
            None => {
                if !shift {
                    self.evs = vec![false; self.cv.len()];
                }
            }
        }
    }

    // ── modal G / R / S ──
    pub(crate) fn modal_start(&mut self, mode: char) {
        let nm = match mode { 'g' => "Move", 'r' => "Rotate", _ => "Scale" };
        if self.edit {
            let sel: Vec<usize> = (0..self.cv.len()).filter(|k| self.evs[*k]).collect();
            if sel.is_empty() {
                self.say("Select a vertex first");
                return;
            }
            self.push_undo();
            self.modal = Some(Modal { obj: false, mode, ax: -1, start: self.mouse, i: 1, pos: self.pos[1], rot: self.rot, scl: self.scl, cv: self.cv.clone(), sel, pre: None, undo_on_cancel: false });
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
            self.modal = Some(Modal { obj: true, mode, ax: -1, start: self.mouse, i, pos: self.pos[i], rot: self.rot, scl: self.scl, cv: self.cv.clone(), sel: vec![], pre: None, undo_on_cancel: false });
        }
        self.say(format!("{nm} - X / Y / Z axis, click or Enter confirm, Esc cancel"));
    }

    pub(crate) fn modal_update(&mut self) {
        let (Some(m), Some(area)) = (self.modal.clone(), self.vp) else { return };
        if m.pre.is_some() {
            return self.edit_op_update();
        }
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
                    for k2 in 0..self.cv.len() {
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

    pub(crate) fn modal_end(&mut self, ok: bool) {
        if let Some(m) = self.modal.take() {
            if !ok && m.pre.is_some() {
                self.undo.pop();
                if let Some(p) = m.pre.as_deref() {
                    self.edit_op_restore(p);
                }
                self.say("Cancelled");
            } else if !ok {
                self.undo.pop();
                if m.obj {
                    self.pos[m.i] = m.pos;
                    self.rot = m.rot;
                    self.scl = m.scl;
                } else {
                    self.cv = m.cv;
                }
                self.say("Cancelled");
                if m.undo_on_cancel {
                    self.undo_step();
                }
            }
        }
    }

    // ── sculpt ──
    pub(crate) fn sculpt_at(&mut self, area: R4, pt: [f32; 2], dl: [f32; 2]) {
        let pr = self.proj(area);
        let rad = self.gv("brush_size", 100.0).max(4.0);
        let k = (self.gv("brush_str", 0.5) * 4.0 * 0.03).min(0.4);
        let sg = if self.gv("dir", 0.0) > 0.5 { -1.0_f32 } else { 1.0 };
        let mut cen = [0.0_f32; 3];
        for v in &self.cv {
            cen = add(cen, *v);
        }
        cen = mul(cen, 1.0 / self.cv.len().max(1) as f32);
        let mut nv = self.cv.clone();
        for i in 0..self.cv.len() {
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
    pub(crate) fn gizmo_center(&self, r: R4) -> [f32; 2] {
        [r[0] + r[2] - 46.0, r[1] + 40.0]
    }

    pub(crate) fn gizmo_axes(&self, r: R4) -> Vec<GAx> {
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

    pub(crate) fn gizmo_on(&self, a: R4) -> bool {
        self.view.gizmo && a[2] > 150.0 && a[3] > 170.0
    }
}
