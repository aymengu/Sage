//! CPU display-list drawing of the 3D scene (replaced by the wgpu viewport later).

use crate::prelude::*;
use super::multi::OTHER_MESH;

/// The dots of the edit overlay in screen units (see `Blender::edit_dots`).
#[derive(Default)]
struct EditDots {
    plain: Vec<[f32; 2]>,
    picked: Vec<[f32; 2]>,
    face_off: Vec<[f32; 2]>,
    face_on: Vec<[f32; 2]>,
}

impl Blender {
    // ───────────────────────── scene drawing ─────────────────────────
    pub(crate) fn draw_scene(&self, d: &mut Dl, r: R4) {
        let _s = super::bench::span("draw_scene");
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
        for i in self.others() {
            obs.push((pr.q(self.obj_wpos(i))[2], OTHER_MESH + i));
        }
        if v.overlays && !v.cam && self.visible(0) {
            obs.push((pr.q(self.obj_pos(0))[2], 0));
        }
        if v.overlays && self.visible(2) {
            obs.push((pr.q(self.obj_pos(2))[2], 2));
        }
        obs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in obs {
            match k {
                1 => {
                    let t = Instant::now();
                    self.draw_cube(d, &pr);
                    self.draw_edit(d, &pr);
                    self.ovc.prof.draw_ms.ema(t.elapsed().as_secs_f32() * 1e3);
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
                    let oc = c(self.sel_color(self.mesh_slot));
                    d.ring(s, 5.0, 1.2, oc);
                    d.circle(s, 1.5, oc);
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
        // Overlays off: the cage's wire is an overlay in solid / material view. (Wireframe shading IS the wire.)
        if !v.overlays && v.shading != 0 {
            return;
        }
        // In Edit Mode the edit overlay draws the edges (dark, with the picked ones orange); the object's own
        // orange cage wire underneath only made them look pale.
        if self.editing() && v.overlays {
            return;
        }
        let sel = self.is_sel(self.mesh_slot);
        // Solid / material view in Object Mode is like Blender's: no wireframe, only an orange outline round the
        // selected object's silhouette (hidden where another object is in front of it). Kept between frames
        // until the view or the mesh changes (`overlay_cache.rs`).
        if v.shading != 0 && !v.xray && !self.wire_only() {
            // Like Blender, no selection outline while sculpting (it was the largest cost of a sculpt frame on a dense
            // mesh: the depth fill + silhouette search after every stamp). View setting `sculpt_outline` = 1 brings it back.
            if sel && (!self.sculpt || self.gv("sculpt_outline", 0.0) > 0.5) && !self.gpu_outline_drawn() {
                let (segs, paths) = self.outline_segments(pr);
                d.lines_cached(&segs, 2.0, c(self.sel_color(self.mesh_slot)), &paths);
            }
            return;
        }
        let orange = c(0xf5792a);
        // The shaded faces come from the GPU image drawn in `draw_scene`; only edges are drawn here. Every edge
        // once, hidden parts cut away, clipped, and its path tessellated once (`overlay_cache.rs`).
        let ov = self.edit_overlay(pr);
        let (w, col) = if self.wire_only() {
            (if sel { 1.4 } else { 1.0 }, if sel { orange } else { c(0xc8c8c8) })
        } else if v.xray {
            (if sel { 1.2 } else { 0.9 }, if sel && v.overlays { orange } else { c(0xd0d0d0) })
        } else {
            (if sel { 1.6 } else { 0.8 }, if sel && v.overlays { orange } else { c(0x0a0a0a) })
        };
        d.lines_cached(ov.wire(self, pr), w, col, &ov.wire_paths);
    }

    pub(crate) fn draw_edit(&self, d: &mut Dl, pr: &Proj) {
        // Overlays off hides every edit overlay: edges, points, face dots and the face tint.
        if !self.editing() || !self.view.overlays {
            return;
        }
        // Everything below is cached between frames (`overlay_cache.rs`): the depth buffer, the visible edges and
        // points, their screen positions, the stroked paths, the picked edges and the face tint. A frame in which
        // nothing in the picture changed only replays them (a hover, a status update).
        let ov = self.edit_overlay(pr);
        // Face mode: selected faces are tinted. Like Blender, the dot in every face's middle only shows in
        // X-ray; otherwise the tint shows which face is picked.
        if self.ed.mode == SelectMode::Face && !self.gpu_marks() {
            if let Some((polys, paths)) = ov.tint(self, pr) {
                d.tint_cached(&polys, ca(0xffa028, 0.28), &paths);
            }
        }
        // Blender's edit edges are dark on the shaded surface; only the see-through wire (no solid image) needs light ones.
        let wire_col = if self.wire_only() { c(0xf2f2f2) } else { c(0x0a0a0a) };
        // The GPU already drew the edges into the solid image (`gpu_wire_wanted`, depth-tested there): the CPU does not
        // cut them against its depth buffer; the same goes for picked edges, vertex points, X-ray face dots and the face
        // tint. Only the depth buffer used for picking stays on the CPU.
        let gpu_wire = self.gpu_marks();
        let no_segs: std::rc::Rc<Vec<[f32; 4]>> = Default::default();
        let segs = if gpu_wire { &no_segs } else { ov.segs(self, pr) };
        let chosen = if gpu_wire { None } else { ov.chosen(self, pr) };
        // A dense mesh has more edges and points than gpui can take as vector primitives every frame: they are drawn
        // once into one image (kept until the view, the mesh or the selection changes) and that is painted instead.
        let dense_dots = match self.ed.mode {
            SelectMode::Vertex if !gpu_wire => ov.points(self, pr).shown,
            SelectMode::Face if self.view.xray && !gpu_wire => ov.face_dots(self, pr).len(),
            _ => 0,
        };
        // With the GPU wire `segs` is empty, but the picked edges can still be many: they decide the dense image then.
        let drawn_lines = if gpu_wire { 0 } else { segs.len() };
        if drawn_lines > RASTER_ABOVE || dense_dots > RASTER_ABOVE {
            if self.draw_edit_image(d, &ov, pr, segs, chosen.as_ref().map(|c| &c.0), wire_col) {
                return;
            }
        }
        d.lines_cached(segs, 1.0, wire_col, &ov.seg_paths);
        if let Some((chosen, paths)) = &chosen {
            d.lines_cached(chosen, 2.0, c(0xffa028), paths);
        }
        let dots = self.edit_dots(&ov, pr);
        d.dots(&dots.face_off, 2.2, c(0x101010));
        d.dots(&dots.face_on, 2.2, c(0xffa028));
        d.dots(&dots.plain, 3.0, c(0xbbbbbb));
        d.dots(&dots.plain, 2.3, c(0x101010));
        d.dots(&dots.picked, 4.2, c(0xffffff));
        d.dots(&dots.picked, 3.2, c(0xffa028));
    }

    /// The points and face dots the current select mode shows, in screen units (from the cached projections).
    /// A mesh with more than `DENSE_POINTS` visible points / face dots shows only the picked ones.
    fn edit_dots(&self, ov: &super::overlay_cache::EditOverlay, pr: &Proj) -> EditDots {
        let mut out = EditDots::default();
        match self.ed.mode {
            // With the GPU wire the X-ray face dots are in the GPU image (`gpu_view.rs`), so the CPU draws none.
            SelectMode::Face if self.view.xray && !self.gpu_marks() => {
                let dots = ov.face_dots(self, pr);
                if dots.len() > DENSE_POINTS {
                    for i in &self.ed.select.faces {
                        if let Ok(k) = dots.binary_search_by_key(i, |q| q.0) {
                            out.face_on.push(dots[k].1);
                        }
                    }
                } else {
                    for (i, s) in dots {
                        if self.ed.select.faces.contains(i) { out.face_on.push(*s) } else { out.face_off.push(*s) }
                    }
                }
            }
            SelectMode::Vertex if !self.gpu_marks() => {
                let pts = ov.points(self, pr);
                for (k, s) in pts.screen.iter().enumerate() {
                    if s[0].is_nan() {
                        continue;
                    }
                    let on = self.ed.select.verts.get(k).copied().unwrap_or(false);
                    if pts.dense && !on {
                        continue;
                    }
                    if on { out.picked.push(*s) } else { out.plain.push(*s) }
                }
            }
            _ => {}
        }
        out
    }

    /// Paints the dense edit overlay (wire, picked edges, points, face dots) as one cached image over the viewport.
    /// False when it cannot (no viewport yet): the caller then draws the vector way.
    fn draw_edit_image(&self, d: &mut Dl, ov: &super::overlay_cache::EditOverlay, pr: &Proj, segs: &[[f32; 4]], chosen: Option<&std::rc::Rc<Vec<[f32; 4]>>>, wire_col: Hsla) -> bool {
        let Some(area) = self.vp else { return false };
        // Physical pixels per UI unit, as the GPU image uses; capped so a huge window cannot make a huge canvas.
        // Same adaptive factor as the GPU image (`GpuView::adapt`): while the view moves slowly the overlay canvas shrinks too.
        let mut s = (self.gpu.scale.clamp(0.5, 2.0) * self.gpu.adapt).clamp(0.4, 2.0);
        if area[2] * area[3] * s * s > 12_000_000.0 {
            s = (12_000_000.0 / (area[2] * area[3])).sqrt().clamp(0.4, 2.0);
        }
        let (w, h) = (((area[2] * s).round() as u32).max(1), ((area[3] * s).round() as u32).max(1));
        let mut k = forge_geometry::fast::Fp::new();
        k.u64(ov.key).u64(self.selection_key()).usize(segs.len()).bool(self.view.xray).bool(self.wire_only()).usize(w as usize).usize(h as usize).f32(s);
        let rgb = |col: u32| [(col >> 16) as u8, (col >> 8) as u8, col as u8];
        let wire = if self.wire_only() { rgb(0xf2f2f2) } else { rgb(0x0a0a0a) };
        let _ = wire_col;
        let img = self.overlay_image(k.finish(), w, h, |cv| {
            let p = |x: f32, y: f32| [(x - area[0]) * s, (y - area[1]) * s];
            for g in segs {
                cv.line(p(g[0], g[1]), p(g[2], g[3]), s, wire);
            }
            if let Some(ch) = chosen {
                for g in ch.iter() {
                    cv.line(p(g[0], g[1]), p(g[2], g[3]), 2.0 * s, rgb(0xffa028));
                }
            }
            let dots = self.edit_dots(ov, pr);
            let mut disc = |pts: &[[f32; 2]], r: f32, col: u32| {
                for q in pts {
                    cv.disc(p(q[0], q[1]), r * s, rgb(col));
                }
            };
            disc(&dots.face_off, 2.2, 0x101010);
            disc(&dots.face_on, 2.2, 0xffa028);
            disc(&dots.plain, 3.0, 0xbbbbbb);
            disc(&dots.plain, 2.3, 0x101010);
            disc(&dots.picked, 4.2, 0xffffff);
            disc(&dots.picked, 3.2, 0xffa028);
        });
        match img {
            Some(img) => {
                d.image(area, img);
                true
            }
            None => false,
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
