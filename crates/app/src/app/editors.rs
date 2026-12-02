//! Image and node editors.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── image / node editors ─────────────────────────
    pub(crate) fn image_editor(&mut self, d: &mut Dl, r: R4, render: bool) {
        d.text(r[0] + 12.0, r[1] + 11.0, "View", 10.0, c(0xdddddd), 0);
        d.text(r[0] + 50.0, r[1] + 11.0, "Image", 10.0, c(0xdddddd), 0);
        d.text(r[0] + 100.0, r[1] + 11.0, if render { "Render Result" } else { "Image" }, 10.0, c(0xf0f0f0), 0);
        if render {
            let br = [r[0] + r[2] - 84.0, r[1] + 3.0, 76.0, 16.0];
            d.rect(br, 3.0, if self.hov(br) { c(0x3d6fe0) } else { c(0x2b2b2b) });
            d.text(br[0] + 38.0, br[1] + 8.0, "Render F12", 9.5, c(0xeeeeee), 1);
            d.hit(br, Act::Cmd(Cmd::Render));
        }
        let body = [r[0] + 2.0, r[1] + 22.0, r[2] - 4.0, r[3] - 24.0];
        if body[2] < 30.0 || body[3] < 30.0 {
            return;
        }
        d.rect(body, 0.0, c(0x151515));
        let asp = (self.gv("res_x", 1920.0) / self.gv("res_y", 1080.0).max(1.0)).clamp(0.2, 5.0);
        let a = (body[2] - 16.0).max(10.0).min((body[3] - 16.0).max(10.0) * asp);
        let fr = [body[0] + (body[2] - a) / 2.0, body[1] + (body[3] - a / asp) / 2.0, a, a / asp];
        let cs = 12.0_f32;
        for iy in 0..(fr[3] / cs).ceil() as i32 {
            for ix in 0..(fr[2] / cs).ceil() as i32 {
                let cell = [fr[0] + ix as f32 * cs, fr[1] + iy as f32 * cs, cs.min(fr[0] + fr[2] - (fr[0] + ix as f32 * cs)), cs.min(fr[1] + fr[3] - (fr[1] + iy as f32 * cs))];
                d.rect(cell, 0.0, if (ix + iy) % 2 == 0 { c(0x2e2e2e) } else { c(0x252525) });
            }
        }
        if render && self.rendered {
            let ws = self.gv("wstr", 1.0);
            let wc = [self.gv("wr", 0.05), self.gv("wg", 0.05), self.gv("wb", 0.05)].map(|x| (x.max(0.0).powf(1.0 / 2.2) * 255.0 * ws).clamp(0.0, 255.0));
            d.rect(fr, 0.0, cf(wc[0], wc[1], wc[2]));
            d.clip = Some(fr);
            let (y, pi, dd) = self.cam_orient();
            let pr = Proj { e: self.cam_pos(), b: basis(y, pi), fp: fr[2] / 0.72, cx: fr[0] + fr[2] / 2.0, cy: fr[1] + fr[3] / 2.0, ortho: false, dist: dd };
            if let Some(poly) = pr.poly(&[[-9., -9., 0.], [9., -9., 0.], [9., 9., 0.], [-9., 9., 0.]]) {
                d.poly(&poly, c(0x3a3a3a));
            }
            if self.visible(self.mesh_slot) {
                let verts: Vec<V3> = self.ed.mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
                let wn = self.world_normals(&verts);
                let mut faces: Vec<(usize, f32)> = vec![];
                for (i, f) in self.ed.mesh.faces.iter().enumerate() {
                    let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 1.0 / f.len().max(1) as f32);
                    if dot(wn[i], sub(pr.e, cen)) > 0.0 {
                        faces.push((i, f.iter().map(|k| pr.q(verts[*k])[2]).sum::<f32>()));
                    }
                }
                faces.sort_by(|a, b| b.1.total_cmp(&a.1));
                let mc = [self.gv("mr", 1.0), self.gv("mg", 0.62), self.gv("mb", 0.4)];
                let (met, rough) = (self.gv("met", 0.0), self.gv("rough", 0.5));
                for (i, _) in faces {
                    let n = wn[i];
                    let sh = dot([dot(n, pr.b.r), dot(n, pr.b.u), -dot(n, pr.b.f)], LV).max(0.0);
                    let g = 120.0 + 100.0 * sh;
                    let dk = 1.0 - 0.5 * met;
                    let spc = (1.0 - rough) * 40.0 * sh.powi(8);
                    let pts: Vec<V3> = self.ed.mesh.faces[i].iter().map(|k| verts[*k]).collect();
                    if let Some(poly) = pr.poly(&pts) {
                        d.poly(&poly, cf(g * mc[0] * dk + spc, g * mc[1] * dk + spc, g * mc[2] * dk + spc));
                    }
                }
            }
            d.clip = None;
        } else if render {
            d.text(fr[0] + fr[2] / 2.0, fr[1] + fr[3] / 2.0, "Press F12 to render", 11.0, c(0x888888), 1);
        }
        d.frame(fr, 0.0, 0.8, c(0x555555));
    }

    pub(crate) fn node_editor(&self, d: &mut Dl, r: R4) {
        for (i, n) in ["Object", "View", "Select", "Add", "Node", "Slot 1", "Material"].iter().enumerate() {
            d.text(r[0] + 10.0 + i as f32 * 48.0, r[1] + 11.0, n, 10.0, c(0xdddddd), 0);
        }
        let body = [r[0] + 2.0, r[1] + 22.0, r[2] - 4.0, r[3] - 40.0];
        if body[2] < 60.0 || body[3] < 60.0 {
            return;
        }
        d.rect(body, 0.0, c(0x1a1a1a));
        d.clip = Some(body);
        let mut gx = body[0] + 6.0;
        while gx < body[0] + body[2] {
            let mut gy = body[1] + 6.0;
            while gy < body[1] + body[3] {
                d.rect([gx, gy, 1.2, 1.2], 0.0, c(0x2c2c2c));
                gy += 16.0;
            }
            gx += 16.0;
        }
        let g = c(0x63c76a);
        let gray = c(0x9a9a9a);
        let node = |d: &mut Dl, x: f32, y: f32, w: f32, title: &str, hc: u32, rows: &[(&str, &str, Hsla, bool)]| -> Vec<[f32; 2]> {
            let h = 16.0 + rows.len() as f32 * 14.0;
            d.rect([x, y, w, h], 4.0, c(0x2b2b2b));
            d.rect([x, y, w, 16.0], 4.0, c(hc));
            d.frame([x, y, w, h], 4.0, 0.8, c(0x111111));
            d.text(x + 8.0, y + 8.0, title, 9.5, c(0xffffff), 0);
            let mut out = vec![];
            for (i, (n, v, col, is_out)) in rows.iter().enumerate() {
                let yy = y + 16.0 + i as f32 * 14.0 + 7.0;
                let sx = if *is_out { x + w } else { x };
                d.circle([sx, yy], 3.2, *col);
                if v.is_empty() {
                    d.text(if *is_out { x + w - 9.0 } else { x + 9.0 }, yy, n, 9.0, c(0xd0d0d0), if *is_out { 2 } else { 0 });
                } else {
                    d.rect([x + 6.0, yy - 5.5, w - 12.0, 11.0], 3.0, c(0x4a4a4a));
                    d.text(x + 10.0, yy, n, 9.0, c(0xdddddd), 0);
                    d.text(x + w - 10.0, yy, v, 9.0, c(0xffffff), 2);
                }
                out.push([sx, yy]);
            }
            out
        };
        let (bx, by) = (body[0] + 40.0, body[1] + 20.0);
        let mcol = cf(self.gv("mr", 1.0) * 255.0, self.gv("mg", 0.62) * 255.0, self.gv("mb", 0.4) * 255.0);
        let met = format!("{:.3}", self.gv("met", 0.0));
        let rou = format!("{:.3}", self.gv("rough", 0.5));
        let sa = node(d, bx, by, 150.0, "Principled BSDF", 0x2e6b3a, &[("BSDF", "", g, true), ("Base Color", "", mcol, false), ("Metallic", &met, gray, false), ("Roughness", &rou, gray, false), ("IOR", "1.500", gray, false), ("Alpha", "1.000", gray, false), ("Normal", "", c(0x7a7ae0), false)]);
        let so = node(d, bx + 250.0, by, 110.0, "Material Output", 0x8b2a2a, &[("All", "", gray, false), ("Surface", "", g, false), ("Volume", "", g, false), ("Displacement", "", c(0x7a7ae0), false)]);
        let (a, b) = (sa[0], so[1]);
        let dx = ((b[0] - a[0]).abs() * 0.5).max(20.0);
        let (p1, p2) = ([a[0] + dx, a[1]], [b[0] - dx, b[1]]);
        let pts: Vec<[f32; 2]> = (0..=24).map(|i| {
            let t = i as f32 / 24.0;
            let u = 1.0 - t;
            [0, 1].map(|k| a[k] * u * u * u + p1[k] * 3.0 * u * u * t + p2[k] * 3.0 * u * t * t + b[k] * t * t * t)
        }).collect();
        let segs: Vec<[f32; 4]> = pts.windows(2).map(|q| [q[0][0], q[0][1], q[1][0], q[1][1]]).collect();
        d.lines(&segs, 1.6, g);
        d.clip = None;
        d.text(r[0] + 10.0, r[1] + r[3] - 9.0, "Cube  >  Cube  >  Material", 9.5, c(0xaaaaaa), 0);
    }
}
