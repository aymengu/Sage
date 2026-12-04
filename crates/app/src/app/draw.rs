//! CPU display-list drawing of the 3D scene (replaced by the wgpu viewport later).

use crate::prelude::*;
use super::multi::OTHER_MESH;

impl Blender {
    // ───────────────────────── scene drawing ─────────────────────────
    pub(crate) fn draw_scene(&self, d: &mut Dl, r: R4) {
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
        if self.gpu_solid_active() {
            if let Some(img) = &self.gpu.frame {
                d.image(self.gpu.area, img.clone());
            }
        }
        let mut obs: Vec<(f32, usize)> = vec![];
        if self.visible(self.mesh_slot) {
            obs.push((if self.editing() { -1e9 } else { pr.q(self.obj_wpos(self.mesh_slot))[2] }, 1));
        }
        // Every other mesh of the scene (read from the document); kinds 0 / 1 / 2 are camera / active mesh / light.
        if !self.world() {
            for i in self.others() {
                obs.push((pr.q(self.obj_wpos(i))[2], OTHER_MESH + i));
            }
        }
        // The Test world hides the camera and light: they are not part of it.
        if v.overlays && !v.cam && !self.world() && self.visible(0) {
            obs.push((pr.q(self.obj_pos(0))[2], 0));
        }
        if v.overlays && !self.world() && self.visible(2) {
            obs.push((pr.q(self.obj_pos(2))[2], 2));
        }
        obs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in obs {
            match k {
                1 => {
                    self.draw_cube(d, &pr);
                    self.draw_edit(d, &pr);
                }
                0 => self.draw_camera(d, &pr),
                2 => self.draw_light(d, &pr),
                k => self.draw_other_mesh(d, &pr, k - OTHER_MESH),
            }
        }
        if let Some(x) = &self.modal {
            let ax = if x.mode == 'r' && x.ax < 0 { 2 } else { x.ax };
            if ax >= 0 {
                let mut e = [0.0_f32; 3];
                e[ax as usize] = 1.0;
                let org = if x.mode == 'g' && x.obj { self.parent_world(x.i).map_or(x.pos, |p| p.transform_point3(Vec3::from(x.pos)).to_array()) } else { self.obj_wpos(x.i) };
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
            if self.is_sel(self.mesh_slot) && self.visible(self.mesh_slot) {
                if let Some(s) = pr.pt(self.obj_wpos(self.mesh_slot)) {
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

    pub(crate) fn draw_cube(&self, d: &mut Dl, pr: &Proj) {
        let v = &self.view;
        // The test world's 1500+ cage quads would only cover the surface with black lines.
        if self.world() && v.shading != 0 && !self.editing() {
            return;
        }
        // Overlays off: the cage's wire is an overlay in solid / material view. (Wireframe shading IS the wire.)
        if !v.overlays && v.shading != 0 {
            return;
        }
        // In Edit Mode the edit overlay draws the edges (dark, with the picked ones orange); the object's own
        // orange cage wire underneath only made them look pale.
        if self.editing() && v.overlays {
            return;
        }
        let verts: Vec<V3> = self.ed.mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
        let sel = self.is_sel(self.mesh_slot);
        // Solid / material view in Object Mode is like Blender's: no wireframe, only an orange outline round the
        // selected object's silhouette (hidden where another object is in front of it).
        if v.shading != 0 && !v.xray && !self.wire_only() {
            if sel {
                let occ = self.occluder_scene(pr);
                d.lines(&super::occlude::silhouette_segments(pr, &verts, &self.ed.mesh.faces, occ.as_ref()), 2.0, c(0xffa028));
            }
            return;
        }
        let wn = self.world_normals(&verts);
        let mut faces: Vec<(usize, f32)> = vec![];
        for (i, f) in self.ed.mesh.faces.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 1.0 / f.len().max(1) as f32);
            let n = wn[i];
            let front = if pr.ortho { dot(n, pr.b.ph) > 0.0 } else { dot(n, sub(pr.e, cen)) > 0.0 };
            // Hidden by depth (the occluder), not by facing, so the back of a wall keeps its edges.
            let _ = front;
            {
                faces.push((i, f.iter().map(|k| pr.q(verts[*k])[2]).sum::<f32>()));
            }
        }
        faces.sort_by(|a, b| b.1.total_cmp(&a.1));
        let orange = c(0xf5792a);
        // The shaded faces come from the GPU image drawn in `draw_scene`; only edges are drawn here.
        let occ = self.occluder(pr);
        let mut seen = HashSet::new();
        let mut edges = vec![];
        for (i, _) in &faces {
            let f = &self.ed.mesh.faces[*i];
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                if seen.insert((a.min(b), a.max(b))) {
                    match &occ {
                        // Solid view: only the parts of the edge that are not behind a face.
                        Some(o) => edges.extend(o.segments(pr, verts[a], verts[b])),
                        None => edges.extend(pr.line(verts[a], verts[b])),
                    }
                }
            }
        }
        for (a, b) in &self.ed.mesh.loose {
            if *a < verts.len() && *b < verts.len() && seen.insert((*a, *b)) {
                match &occ {
                    Some(o) => edges.extend(o.segments(pr, verts[*a], verts[*b])),
                    None => edges.extend(pr.line(verts[*a], verts[*b])),
                }
            }
        }
        let (w, col) = if self.wire_only() {
            (if sel { 1.4 } else { 1.0 }, if sel { orange } else { c(0xc8c8c8) })
        } else if v.xray {
            (if sel { 1.2 } else { 0.9 }, if sel && v.overlays { orange } else { c(0xd0d0d0) })
        } else {
            (if sel { 1.6 } else { 0.8 }, if sel && v.overlays { orange } else { c(0x0a0a0a) })
        };
        d.lines(&edges, w, col);
    }

    pub(crate) fn draw_edit(&self, d: &mut Dl, pr: &Proj) {
        // Overlays off hides every edit overlay: edges, points, face dots and the face tint.
        if !self.editing() || !self.view.overlays {
            return;
        }
        let verts: Vec<V3> = self.ed.mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
        let occ = self.occluder(pr);
        let (vis, edges) = self.edit_topo_with(pr, occ.as_ref());
        let segs_of = |a: usize, b: usize| -> Vec<[f32; 4]> {
            match &occ {
                // Solid view: only the parts of an edge that are not behind a face.
                Some(o) => o.segments(pr, verts[a], verts[b]),
                None => pr.line(verts[a], verts[b]).into_iter().collect(),
            }
        };
        let segs: Vec<[f32; 4]> = edges.iter().flat_map(|(a, b)| segs_of(*a, *b)).collect();
        // Face mode: selected faces are tinted. Like Blender, the dot in every face's middle only shows in
        // X-ray; otherwise the tint shows which face is picked.
        let see_through = self.view.xray;
        let mut face_dots = vec![];
        if self.ed.mode == SelectMode::Face {
            for (i, p) in self.front_faces(pr) {
                let on = self.ed.select.faces.contains(&i);
                if occ.as_ref().is_some_and(|o| !o.face_mostly_visible(pr, &p)) {
                    continue;
                }
                if on {
                    if let Some(poly) = pr.poly(&p) {
                        // A concave face (L shape after an inset / dissolve) is split into triangles so
                        // the tint cannot spill over the neighbour that sits in its notch.
                        if forge_geometry::polygon2d::is_convex(&poly) {
                            d.poly(&poly, ca(0xffa028, 0.28));
                        } else {
                            for t in forge_geometry::polygon2d::triangulate(&poly) {
                                d.poly(&[poly[t[0]], poly[t[1]], poly[t[2]]], ca(0xffa028, 0.28));
                            }
                        }
                    }
                }
                if !see_through {
                    continue;
                }
                // The dot is a fixed point ON the face (worked out in the face's own plane, not from its
                // outline on screen), so it stays put on the face while the view orbits.
                let on_face = forge_geometry::polygon2d::interior_point_3d(&p).unwrap_or_else(|| mul(p.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / p.len().max(1) as f32));
                if let Some(s) = pr.pt(on_face) {
                    face_dots.push((s, on));
                }
            }
        }
        // Blender's edit edges are dark on the shaded surface; only the see-through wire (no solid image) needs light ones.
        d.lines(&segs, 1.0, if self.wire_only() { c(0xf2f2f2) } else { c(0x0a0a0a) });
        let chosen: Vec<[f32; 4]> = edges.iter().filter(|(a, b)| self.ed.select.edges.contains(&((*a).min(*b), (*a).max(*b)))).flat_map(|(a, b)| segs_of(*a, *b)).collect();
        d.lines(&chosen, 2.0, c(0xffa028));
        for (s, on) in face_dots {
            d.circle(s, 2.2, c(if on { 0xffa028 } else { 0x101010 }));
        }
        if self.ed.mode != SelectMode::Vertex {
            return;
        }
        for k in 0..self.ed.mesh.pos.len() {
            if !vis[k] {
                continue;
            }
            if let Some(s) = pr.pt(verts[k]) {
                if self.ed.select.verts[k] {
                    d.circle(s, 4.2, c(0xffffff));
                    d.circle(s, 3.2, c(0xffa028));
                } else {
                    d.circle(s, 3.0, c(0xbbbbbb));
                    d.circle(s, 2.3, c(0x101010));
                }
            }
        }
    }

    pub(crate) fn draw_camera(&self, d: &mut Dl, pr: &Proj) {
        let (y, pi, _) = self.cam_orient();
        let cb = basis(y, pi);
        let pos = self.obj_pos(0);
        let k = |a: f32, b: f32, z: f32| [0, 1, 2].map(|i| pos[i] + cb.r[i] * a + cb.u[i] * b + cb.f[i] * z);
        let sel = self.is_sel(0);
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

    pub(crate) fn draw_light(&self, d: &mut Dl, pr: &Proj) {
        let q = pr.q(self.obj_pos(2));
        if !pr.ok(q) {
            return;
        }
        let s = pr.s(q);
        let rr = (0.22 * pr.fp / if pr.ortho { pr.dist } else { q[2] }).max(4.0);
        let col = if self.is_sel(2) { c(0xf0b84e) } else { c(0x9a8450) };
        d.circle(s, rr * 2.8, ca(0xf4cf6a, 0.09));
        let gd = [self.obj_pos(2)[0], self.obj_pos(2)[1], 0.0];
        if let (Some(a), Some(b)) = (pr.pt(self.obj_pos(2)), pr.pt(gd)) {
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

/// Select Box / Circle / Lasso: a dashed shape with the pointer in front of it, like Blender's tool icons.
fn sel_icon(d: &mut Dl, i: usize, m: [f32; 2], col: Hsla) {
    let p = |x: f32, y: f32| [m[0] + x, m[1] + y];
    let dash = |d: &mut Dl, pts: &[[f32; 2]], closed: bool| {
        let n = if closed { pts.len() } else { pts.len() - 1 };
        for k in 0..n {
            d.dashed(pts[k], pts[(k + 1) % pts.len()], 1.1, col, 1.6);
        }
    };
    match i {
        9 => dash(d, &[p(-7., -6.), p(3., -6.), p(3., 3.), p(-7., 3.)], true),
        10 => {
            let ring: Vec<[f32; 2]> = (0..12).map(|k| {
                let a = k as f32 / 12.0 * TAU;
                p(-2.0 + a.cos() * 5.5, -1.5 + a.sin() * 5.5)
            }).collect();
            for k in (0..12).step_by(2) {
                d.line(ring[k], ring[(k + 1) % 12], 1.1, col);
            }
        }
        _ => {
            dash(d, &[p(-7., -3.), p(-4., -6.5), p(0., -6.), p(3., -3.), p(1., 1.), p(-3., 2.5)], true);
            d.line(p(-3., 2.5), p(-5., 6.), 1.0, col);
        }
    }
    // the pointer, smaller, at the lower right
    d.poly(&[p(1., 0.), p(8., 4.), p(5., 5.), p(6.5, 8.5), p(4.5, 9.2), p(3., 6.), p(1., 8.)], col);
}

pub(crate) fn tool_icon(d: &mut Dl, i: usize, m: [f32; 2], col: Hsla) {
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
        9..=11 => sel_icon(d, i, m, col),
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

// ───────────────────────── header and outliner icons (centre `m`, about 14 px) ─────────────────────────
pub(crate) fn icon_eye(d: &mut Dl, m: [f32; 2], open: bool, col: Hsla) {
    let top: Vec<[f32; 4]> = (0..8).map(|k| {
        let (a, b) = (k as f32 / 8.0, (k + 1) as f32 / 8.0);
        let f = |t: f32| [m[0] - 6.0 + 12.0 * t, m[1] - (std::f32::consts::PI * t).sin() * 3.6];
        [f(a)[0], f(a)[1], f(b)[0], f(b)[1]]
    }).collect();
    let bot: Vec<[f32; 4]> = (0..8).map(|k| {
        let (a, b) = (k as f32 / 8.0, (k + 1) as f32 / 8.0);
        let f = |t: f32| [m[0] - 6.0 + 12.0 * t, m[1] + (std::f32::consts::PI * t).sin() * 3.6];
        [f(a)[0], f(a)[1], f(b)[0], f(b)[1]]
    }).collect();
    d.lines(&top, 1.1, col);
    d.lines(&bot, 1.1, col);
    if open {
        d.circle(m, 1.9, col);
    } else {
        d.line([m[0] - 5.0, m[1] + 4.5], [m[0] + 5.0, m[1] - 4.5], 1.2, col);
    }
}
pub(crate) fn icon_wire(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.ring(m, 4.6, 1.1, col);
    d.line([m[0] - 4.6, m[1]], [m[0] + 4.6, m[1]], 0.9, col);
    d.line([m[0], m[1] - 4.6], [m[0], m[1] + 4.6], 0.9, col);
}
pub(crate) fn icon_solid(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.circle(m, 4.6, col);
}
pub(crate) fn icon_material(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.ring(m, 4.6, 1.1, col);
    d.circle([m[0] - 1.2, m[1] + 0.6], 2.6, col);
}
pub(crate) fn icon_render(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.ring(m, 4.6, 1.1, col);
    d.circle([m[0] - 1.4, m[1] - 1.4], 1.5, col);
}
pub(crate) fn icon_xray(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.frame([m[0] - 5.0, m[1] - 5.0, 7.0, 7.0], 0.0, 1.1, col);
    d.frame([m[0] - 2.0, m[1] - 2.0, 7.0, 7.0], 0.0, 1.1, col);
}
pub(crate) fn icon_overlays(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.ring([m[0] - 2.2, m[1]], 3.6, 1.1, col);
    d.ring([m[0] + 2.2, m[1]], 3.6, 1.1, col);
}
pub(crate) fn icon_gizmo(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.line([m[0] - 4.0, m[1] + 4.0], [m[0] + 3.0, m[1] - 3.0], 1.3, col);
    d.tri([m[0] + 4.5, m[1] - 4.5], 2.2, 1.0, col);
    d.line([m[0] - 4.0, m[1] + 4.0], [m[0] - 4.0, m[1] - 3.0], 1.0, col);
    d.line([m[0] - 4.0, m[1] + 4.0], [m[0] + 3.0, m[1] + 4.0], 1.0, col);
}
pub(crate) fn icon_snap(d: &mut Dl, m: [f32; 2], col: Hsla) {
    // a magnet: a U with two tips
    let pts: Vec<[f32; 2]> = (0..=10).map(|k| {
        let a = std::f32::consts::PI * k as f32 / 10.0;
        [m[0] + a.cos() * 4.0, m[1] - 0.5 + a.sin() * 4.0]
    }).collect();
    let segs: Vec<[f32; 4]> = pts.windows(2).map(|w| [w[0][0], w[0][1], w[1][0], w[1][1]]).collect();
    d.lines(&segs, 1.6, col);
    d.line([m[0] - 4.0, m[1] - 0.5], [m[0] - 4.0, m[1] - 4.5], 1.6, col);
    d.line([m[0] + 4.0, m[1] - 0.5], [m[0] + 4.0, m[1] - 4.5], 1.6, col);
}
/// Sculpt brushes (index into `BRUSHES`).
pub(crate) fn brush_icon(d: &mut Dl, i: usize, m: [f32; 2], col: Hsla) {
    let p = |x: f32, y: f32| [m[0] + x, m[1] + y];
    match i {
        0 => {
            d.circle(p(-2.5, 2.5), 3.0, col);
            d.line(p(0.0, 0.0), p(5.5, -5.5), 1.8, col);
        }
        1 => d.poly(&[p(-6.0, 3.0), p(-3.0, -3.0), p(6.0, -3.0), p(3.0, 3.0)], col),
        2 => tool_icon(d, 2, m, col),
        _ => {
            let pts: Vec<[f32; 2]> = (0..=12).map(|k| {
                let t = k as f32 / 12.0;
                p(-6.0 + 12.0 * t, (t * std::f32::consts::TAU * 1.5).sin() * 2.5)
            }).collect();
            let segs: Vec<[f32; 4]> = pts.windows(2).map(|w| [w[0][0], w[0][1], w[1][0], w[1][1]]).collect();
            d.lines(&segs, 1.3, col);
        }
    }
}
