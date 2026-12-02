//! The 3D viewport panel.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── viewport ─────────────────────────
    pub(crate) fn viewport(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        let (hh, tbw) = (40.0, 40.0);
        d.rect(r, 5.0, c(0x1c1c1c));
        let area = [x + tbw - 6.0, y + hh, w - tbw + 6.0, h - hh];
        self.vp = Some(area);
        if self.view.shading >= 2 {
            d.rect(area, 0.0, if self.view.shading == 3 { c(0x58564a) } else { c(0x4b4a40) });
        }
        self.update_gpu_solid(area);
        d.clip = Some(area);
        self.draw_scene(d, area);
        for s in &self.ann {
            if s.len() > 1 {
                let segs: Vec<[f32; 4]> = s.windows(2).map(|q| [q[0][0], q[0][1], q[1][0], q[1][1]]).collect();
                d.lines(&segs, 1.8, c(0xf5d442));
            }
        }
        if self.view.overlays {
            let pr = self.proj(area);
            let pts: Vec<[f32; 2]> = self.meas.iter().filter_map(|q| pr.pt(*q)).collect();
            for s in &pts {
                d.circle(*s, 3.5, c(0x111111));
                d.circle(*s, 2.6, c(0xffffff));
            }
            if self.meas.len() == 2 && pts.len() == 2 {
                d.dashed(pts[0], pts[1], 1.4, c(0xf5792a), 5.0);
                let dv = sub(self.meas[0], self.meas[1]);
                d.text((pts[0][0] + pts[1][0]) / 2.0, (pts[0][1] + pts[1][1]) / 2.0 - 8.0, &format!("{:.3} m", dot(dv, dv).sqrt()), 10.0, c(0xffffff), 1);
            }
        }
        if self.sculpt_ok() && inr(area, self.mouse) {
            d.ring(self.mouse, self.gv("brush_size", 100.0), 1.0, ca(0xffffff, 0.65));
            d.ring(self.mouse, self.gv("brush_size", 100.0) * 0.5, 0.7, ca(0xffffff, 0.25));
        }
        d.clip = None;
        // text overlay
        let ox = x + tbw + 2.0;
        d.text(ox, y + hh + 12.0, &self.view.name(), 10.0, c(0xe4e4e4), 0);
        if self.gpu.on {
            let (gw, gh) = self.gpu.size;
            let imp = self.gpu.import_name().map(|n| format!("  |  {n}")).unwrap_or_default();
            let patch = if self.gpu.patch_on && !self.gpu.patch_info.is_empty() { format!("  |  Patch  {}", self.gpu.patch_info) } else { String::new() };
            d.text(ox, y + hh + 48.0, &format!("GPU solid  {gw}x{gh}  {:.1} ms{imp}{patch}", self.gpu.ms), 10.0, c(0x8cc63e), 0);
        }
        d.text(ox, y + hh + if self.gpu.on { 60.0 } else { 48.0 }, &self.polygon_stats(), 10.0, c(0xcccccc), 0);
        let sn = self.sel.map(|i| self.obj_name(i)).unwrap_or_default();
        d.text(ox, y + hh + 24.0, &format!("(1) Collection | {sn}"), 10.0, c(0xe8a04c), 0);
        if self.edit {
            let s = &self.ed.select;
            // The crease of the picked edges stays on screen: one value when they agree, "mixed" when not.
            let crease = if s.edges.is_empty() {
                String::new()
            } else {
                let picked: Vec<(usize, usize)> = s.edges.iter().copied().collect();
                match self.ed.mesh.crease_of(&picked) {
                    Some(v) => format!("    Crease  {v:.2}"),
                    None => "    Crease  mixed".to_string(),
                }
            };
            d.text(ox, y + hh + 36.0, &format!("Vertices  {}/{}    Edges  {}    Faces  {}/{}{crease}", s.vert_count(), self.ed.mesh.pos.len(), s.edges.len(), s.faces.len(), self.ed.mesh.faces.len()), 10.0, c(0xcccccc), 0);
        } else if self.sculpt {
            d.text(ox, y + hh + 36.0, "Vertices  8    Faces  6", 10.0, c(0xcccccc), 0);
        }
        // The rectangle of a box select that is being dragged (a press that has moved a little).
        if let Some(Drag::Box(a, _)) = self.drag {
            if self.mv >= 4.0 {
                let b = self.mouse;
                let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
                let col = c(0xe8e8e8);
                d.line([x0, y0], [x1, y0], 1.0, col);
                d.line([x1, y0], [x1, y1], 1.0, col);
                d.line([x1, y1], [x0, y1], 1.0, col);
                d.line([x0, y1], [x0, y0], 1.0, col);
            }
        }
        if let Some(m) = &self.modal {
            let nm = match m.mode { 'g' => "Move", 'r' => "Rotate", 'i' => "Inset", 'b' => "Bevel", 'l' => "Loop Cut", 'e' => "Edge Slide", _ => "Scale" };
            let axs = if m.ax >= 0 { format!("  along {}", ["X", "Y", "Z"][m.ax as usize]) } else { String::new() };
            let vals: V3 = match m.mode { 'g' => self.obj_pos(m.i), 'r' => self.cube_rot().map(|a| a / D2R), _ => self.cube_scl() };
            let t = if let Some(p) = &m.pre {
                p.status.clone()
            } else if m.obj { format!("{nm}{axs}    X: {:.3}  Y: {:.3}  Z: {:.3}", vals[0], vals[1], vals[2]) } else { format!("{nm}{axs}    {} vertices", m.sel.len()) };
            d.text(area[0] + 12.0, area[1] + area[3] - 22.0, &t, 10.0, c(0xe4e4e4), 0);
            d.text(area[0] + 12.0, area[1] + area[3] - 10.0, if m.pre.is_some() { "Move the mouse to adjust · Click or Enter confirm · Esc cancel" } else { "X / Y / Z constrain axis · Click or Enter confirm · Esc cancel" }, 9.0, c(0x9a9a9a), 0);
        }
        // gizmo + view buttons
        if self.gizmo_on(area) {
            let g = self.gizmo_center(area);
            if self.hov([g[0] - 32.0, g[1] - 32.0, 64.0, 64.0]) {
                d.circle(g, 32.0, ca(0xffffff, 0.07));
            }
            for a in self.gizmo_axes(area) {
                let col = c(a.col);
                if a.pos {
                    d.line(g, [a.x, a.y], 1.4, col);
                    d.circle([a.x, a.y], 5.8, col);
                    d.text(a.x, a.y, a.l, 7.5, c(0x161616), 1);
                } else {
                    d.circle([a.x, a.y], 4.3, Hsla { a: 0.4, ..col });
                    d.ring([a.x, a.y], 4.3, 1.0, Hsla { a: 0.8, ..col });
                }
            }
            for j in 0..4u8 {
                let b = [area[0] + area[2] - 16.0, g[1] + 42.0 + j as f32 * 20.0];
                let on = (j == 2 && self.view.cam) || (j == 3 && self.view.ortho);
                d.circle(b, 9.0, if on { c(0x3d6fe0) } else { c(0x2b2b2b) });
                d.ring(b, 9.0, 0.8, c(0x3d3d3d));
                let st = c(0xdddddd);
                match j {
                    0 => {
                        d.ring([b[0] - 1.0, b[1] - 1.0], 3.2, 1.2, st);
                        d.line([b[0] + 1.5, b[1] + 1.5], [b[0] + 4.0, b[1] + 4.0], 1.2, st);
                    }
                    1 => d.lines(&[[b[0] - 4.0, b[1], b[0] + 4.0, b[1]], [b[0], b[1] - 4.0, b[0], b[1] + 4.0]], 1.2, st),
                    2 => {
                        d.frame([b[0] - 4.0, b[1] - 2.5, 6.0, 5.0], 0.5, 1.2, st);
                        d.tri([b[0] + 3.5, b[1]], 2.0, -1.0, st);
                    }
                    _ => {
                        d.frame([b[0] - 3.5, b[1] - 3.5, 7.0, 7.0], 0.0, 1.2, st);
                        d.lines(&[[b[0], b[1] - 3.5, b[0], b[1] + 3.5], [b[0] - 3.5, b[1], b[0] + 3.5, b[1]]], 0.8, st);
                    }
                }
                d.hit([b[0] - 9.0, b[1] - 9.0, 18.0, 18.0], Act::VB(j));
            }
        }
        // left toolbar
        if self.sculpt {
            d.rect([x + 8.0, y + hh + 8.0, 26.0, 11.0 * 24.0], 3.0, c(0x222222));
            for i in 0..11usize {
                let br = [x + 8.0, y + hh + 8.0 + i as f32 * 24.0, 26.0, 23.0];
                if self.brush == i {
                    d.rect(br, 3.0, c(0x3d6fe0));
                } else if self.hov(br) {
                    d.rect(br, 3.0, c(0x2c2c2c));
                }
                d.text(br[0] + 13.0, br[1] + 11.5, BAB[i], 9.5, if self.brush == i { c(0xffffff) } else { c(0xcccccc) }, 1);
                d.hit(br, Act::Brush(i));
            }
        } else {
            d.rect([x + 8.0, y + hh + 8.0, 26.0, 9.0 * 29.0], 3.0, c(0x222222));
            let cols = [0xf2c46a, 0xf0705a, 0x6fd0f0, 0x8cd860, 0xf0a050, 0xc0a0f0, 0xf5d442, 0x7fd4ee, 0xe8a04c];
            for i in 0..9usize {
                let br = [x + 8.0, y + hh + 8.0 + i as f32 * 29.0, 26.0, 27.0];
                if self.tool == i {
                    d.rect(br, 3.0, c(0x3a3a3a));
                } else if self.hov(br) {
                    d.rect(br, 3.0, c(0x2c2c2c));
                }
                tool_icon(d, i, [br[0] + 13.0, br[1] + 13.5], if self.tool == i { c(0xffffff) } else { c(cols[i]) });
                d.hit(br, Act::Tool(i));
            }
        }
        // header
        d.rect([x, y, w, hh], 5.0, c(0x1d1d1d));
        let mut hx = x + 6.0;
        d.rect([hx, y + 4.0, 26.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([hx + 5.0, y + 9.0, 9.0, 6.0], 0.5, c(0xf5a54a));
        d.chevron([hx + 20.0, y + 12.0]);
        hx += 30.0;
        let mode = if self.edit { "Edit Mode" } else if self.sculpt { "Sculpt Mode" } else { "Object Mode" };
        let mw = mode.len() as f32 * 6.2 + 22.0;
        d.rect([hx, y + 4.0, mw, 16.0], 3.0, if self.menu.map(|m| m.0) == Some(10) { c(0x3d6fe0) } else { c(0x2b2b2b) });
        d.text(hx + 8.0, y + 12.0, mode, 10.0, c(0xdddddd), 0);
        d.chevron([hx + mw - 8.0, y + 12.0]);
        d.hit([hx, y + 4.0, mw, 16.0], Act::Menu(10, hx, y + 22.0));
        hx += mw + 6.0;
        if self.edit {
            for (i, (n, m)) in [("Vert", SelectMode::Vertex), ("Edge", SelectMode::Edge), ("Face", SelectMode::Face)].into_iter().enumerate() {
                hx = self.hbtn(d, hx, y + 4.0, n, Act::Cmd(Cmd::SelMode(i as u8)), self.ed.mode == m);
            }
        }
        for (id, n) in [(11, "View"), (12, "Select"), (13, "Add"), (14, "Object")] {
            if hx > x + w - 260.0 {
                break;
            }
            hx = self.hmenu(d, hx, y + 4.0, n, id);
        }
        if w > 560.0 {
            hx += 6.0;
            hx = self.hbtn(d, hx, y + 4.0, "Test", Act::Cmd(Cmd::TestWorld), self.world());
            hx = self.hbtn(d, hx, y + 4.0, if self.snap { "Snap On" } else { "Snap Off" }, Act::Cmd(Cmd::Snap), self.snap);
            let _ = self.hbtn(d, hx, y + 4.0, "Global", Act::Noop, false);
        }
        // right: shading group + toggles
        let rx = x + w - 8.0;
        let sx = rx - 4.0 * 16.0;
        d.rect([sx, y + 4.0, 64.0, 16.0], 3.0, c(0x2b2b2b));
        for i in 0..4usize {
            let br = [sx + i as f32 * 16.0, y + 4.0, 16.0, 16.0];
            let on = self.view.shading == i;
            if on {
                d.rect(br, 3.0, c(0x3d6fe0));
            }
            let col = if on { c(0xffffff) } else { c(0xcccccc) };
            let m = [br[0] + 8.0, br[1] + 8.0];
            match i {
                0 => {
                    d.ring(m, 4.0, 1.0, col);
                    d.line([m[0] - 4.0, m[1]], [m[0] + 4.0, m[1]], 0.8, col);
                }
                1 => d.circle(m, 4.0, col),
                2 => {
                    d.ring(m, 4.0, 1.0, col);
                    d.circle([m[0] - 1.0, m[1]], 2.0, col);
                }
                _ => {
                    d.ring(m, 4.0, 1.0, col);
                    d.circle([m[0] - 1.2, m[1] - 1.2], 1.4, col);
                }
            }
            d.hit(br, Act::Shade(i));
        }
        let mut tx = sx - 4.0;
        for (k, on) in [(2u8, self.view.gizmo), (1, self.view.overlays), (0, self.view.xray)] {
            let br = [tx - 17.0, y + 4.0, 17.0, 16.0];
            d.rect(br, 3.0, if on { c(0x3d6fe0) } else if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            let col = if on { c(0xffffff) } else { c(0xbbbbbb) };
            let m = [br[0] + 8.5, br[1] + 8.0];
            match k {
                0 => {
                    d.frame([m[0] - 3.5, m[1] - 3.5, 5.0, 5.0], 0.0, 1.0, col);
                    d.frame([m[0] - 1.5, m[1] - 1.5, 5.0, 5.0], 0.0, 1.0, col);
                }
                1 => {
                    d.ring([m[0] - 1.5, m[1]], 3.0, 1.0, col);
                    d.ring([m[0] + 1.5, m[1]], 3.0, 1.0, col);
                }
                _ => {
                    d.line([m[0] - 3.0, m[1] + 3.0], [m[0] + 3.0, m[1] - 3.0], 1.2, col);
                    d.tri([m[0] + 3.0, m[1] - 3.0], 1.8, 1.0, col);
                }
            }
            d.hit(br, Act::Vtog(k));
            tx -= 20.0;
        }
        // second header row
        let y2 = y + 22.0;
        if self.sculpt {
            let mut bx = x + 6.0;
            let nm = BRUSHES[self.brush.min(10)];
            let bw = nm.len() as f32 * 6.2 + 26.0;
            d.rect([bx, y2, bw, 16.0], 3.0, c(0x2b2b2b));
            d.text(bx + 8.0, y2 + 8.0, nm, 10.0, c(0xdddddd), 0);
            d.chevron([bx + bw - 8.0, y2 + 8.0]);
            bx += bw + 4.0;
            for (k, name, key, def, lo, hi, dec) in [(0, "Size", "brush_size", 100.0, 5.0, 250.0, 0u8), (1, "Strength", "brush_str", 0.5, 0.0, 1.0, 3u8)] {
                let _ = k;
                if bx + 130.0 > x + w - 6.0 {
                    break;
                }
                let sr = [bx, y2, 124.0, 16.0];
                let v = self.gv(key, def);
                d.rect(sr, 3.0, c(0x2b2b2b));
                d.rect([sr[0], sr[1], sr[2] * ((v - lo) / (hi - lo)).clamp(0.0, 1.0), 16.0], 3.0, c(0x3d6fe0));
                d.text(sr[0] + 6.0, y2 + 8.0, name, 9.5, c(0xdddddd), 0);
                d.text(sr[0] + sr[2] - 6.0, y2 + 8.0, &format!("{:.*}", dec as usize, v), 9.5, c(0xdddddd), 2);
                d.hit(sr, Act::Slide(key, lo, hi, dec, sr[0], sr[2]));
                bx += 128.0;
            }
        } else if w > 200.0 {
            let g = [x + 6.0, y2, 82.0, 16.0];
            d.rect(g, 3.0, c(0x2b2b2b));
            d.rect([g[0] + 1.0, g[1], 16.0, 16.0], 3.0, c(0x3d6fe0));
            for k in 0..5usize {
                let m = [g[0] + 9.0 + k as f32 * 16.0, g[1] + 8.0];
                let col = if k == 0 { c(0xffffff) } else { c(0xe8a04c) };
                d.frame([m[0] - 3.0, m[1] - 3.0, 6.0, 6.0], 0.0, 1.0, col);
                if k == 0 || k == 1 {
                    d.rect([m[0] - 1.5, m[1] - 1.5, 3.0, 3.0], 0.0, col);
                }
            }
        }
    }
}
