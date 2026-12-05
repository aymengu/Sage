//! The 3D viewport panel.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── viewport ─────────────────────────
    pub(crate) fn viewport(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        // a second header row: the brush settings (sculpt) or the Select Box / Circle / Lasso settings
        let hh = if self.sculpt || matches!(self.tool, 9..=11) { 46.0 } else { 26.0 };
        let tbw = 124.0;
        d.rect(r, 5.0, c(0x1c1c1c));
        let area = [x + tbw, y + hh, w - tbw, h - hh];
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
        self.draw_region_overlay(d, area);
        d.clip = None;
        // text overlay
        let ox = x + tbw + 8.0;
        d.text_outlined(ox, y + hh + 12.0, &self.view.name(), 10.0, c(0xffffff), 0);
        if self.gpu.on {
            let (gw, gh) = self.gpu.size;
            let imp = self.gpu.import_name().map(|n| format!("  |  {n}")).unwrap_or_default();
            let patch = if self.gpu.patch_on && !self.gpu.patch_info.is_empty() { format!("  |  Patch  {}", self.gpu.patch_info) } else { String::new() };
            d.text_outlined(ox, y + hh + 54.0, &format!("GPU solid  {gw}x{gh}  {:.1} ms{imp}{patch}", self.gpu.ms), 10.0, c(0xffffff), 0);
        }
        d.text_outlined(ox, y + hh + if self.gpu.on { 68.0 } else { 54.0 }, &self.polygon_stats(), 10.0, c(0xffffff), 0);
        if self.edit || self.ovc.prof.gpu_key_ms.get() > 0.0 {
            let pf = &self.ovc.prof;
            d.text_outlined(ox, y + hh + if self.gpu.on { 82.0 } else { 68.0 }, &format!("Timing  overlay draw {:.1} ms  overlay key {:.1} ms  GPU key {:.1} ms  last occluder {:.0} ms", pf.draw_ms.get(), pf.key_ms.get(), pf.gpu_key_ms.get(), pf.occluder_ms.get()), 10.0, c(0xffffff), 0);
        }
        let sn = self.sel.map(|i| self.obj_name(i)).unwrap_or_default();
        d.text_outlined(ox, y + hh + 26.0, &format!("(1) Collection | {sn}"), 10.0, c(0xffffff), 0);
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
            d.text_outlined(ox, y + hh + 40.0, &format!("Vertices  {}/{}    Edges  {}    Faces  {}/{}{crease}", s.vert_count(), self.ed.mesh.pos.len(), s.edges.len(), s.faces.len(), self.ed.mesh.faces.len()), 10.0, c(0xffffff), 0);
        } else if self.sculpt {
            d.text_outlined(ox, y + hh + 40.0, &format!("Vertices  {}    Faces  {}", self.ed.mesh.pos.len(), self.ed.mesh.faces.len()), 10.0, c(0xffffff), 0);
        }
        // The rectangle of a box select that is being dragged (a press that has moved a little).
        if let Some(Drag::Box(a, _)) = self.drag {
            if self.mv >= 4.0 {
                let b = self.mouse;
                let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
                let col = c(0xe8e8e8);
                // A faint fill so the picked area reads as an area, not only as four lines.
                d.rect([x0, y0, x1 - x0, y1 - y0], 0.0, Hsla { a: 0.09, ..col });
                d.line([x0, y0], [x1, y0], 1.0, col);
                d.line([x1, y0], [x1, y1], 1.0, col);
                d.line([x1, y1], [x0, y1], 1.0, col);
                d.line([x0, y1], [x0, y0], 1.0, col);
            }
        }
        if let Some(m) = &self.modal {
            let nm = match m.mode { 'g' => "Move", 'r' => "Rotate", 'i' => "Inset", 'b' => "Bevel", 'l' => "Loop Cut", 'e' => "Edge Slide", 'v' => "Vertex Slide", _ => "Scale" };
            let axs = if m.ax >= 0 { format!("  along {}", ["X", "Y", "Z"][m.ax as usize]) } else { String::new() };
            let vals: V3 = match m.mode { 'g' => self.obj_pos(m.i), 'r' => self.cube_rot().map(|a| a / D2R), _ => self.cube_scl() };
            let t = if let Some(p) = &m.pre {
                p.status.clone()
            } else if m.obj { format!("{nm}{axs}    X: {:.3}  Y: {:.3}  Z: {:.3}", vals[0], vals[1], vals[2]) } else { format!("{nm}{axs}    {} vertices", m.sel.len()) };
            // Slide guide, like Blender's: the active vertex's slide line in yellow, a white dot on the vertex.
            if let Some(g) = m.pre.as_ref().and_then(|p| p.guide) {
                let pr = self.proj(area);
                let yellow = c(0xf0d040);
                let (o, a, b) = (self.cube_t(g.v), self.cube_t(g.neg), self.cube_t(g.pos));
                for (p0, p1) in [(o, a), (o, b)] {
                    if let Some(l) = pr.line(p0, p1) {
                        d.line([l[0], l[1]], [l[2], l[3]], 1.2, yellow);
                    }
                }
                let q = pr.q(o);
                if pr.ok(q) {
                    d.circle(pr.s(q), 3.5, c(0xffffff));
                }
            }
            // Slide amount at the top of the viewport (Blender shows it in the header).
            if matches!(m.pre.as_ref().map(|p| p.kind), Some('e' | 'v')) && !t.is_empty() {
                let w = 8.0 + 6.2 * t.chars().count() as f32;
                d.rect([area[0] + area[2] / 2.0 - w / 2.0, area[1] + 6.0, w, 18.0], 4.0, ca(0x1a1a1a, 0.8));
                d.text(area[0] + area[2] / 2.0, area[1] + 15.0, &t, 10.0, c(0xe4e4e4), 1);
            }
            d.text(area[0] + 12.0, area[1] + area[3] - 22.0, &t, 10.0, c(0xe4e4e4), 0);
            d.text(area[0] + 12.0, area[1] + area[3] - 10.0, if matches!(m.pre.as_ref().map(|p| p.kind), Some('e' | 'v')) { "Move the mouse to adjust · Hold Alt: edges / surface · Tab: switch and keep · Click or Enter confirm · Esc cancel" } else if m.pre.is_some() { "Move the mouse to adjust · Click or Enter confirm · Esc cancel" } else { "X / Y / Z constrain axis · Click or Enter confirm · Esc cancel" }, 9.0, c(0x9a9a9a), 0);
        }
        self.draw_clipboard(d, area);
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
                    1 => {
                        d.lines(&[[b[0] - 4.0, b[1], b[0] + 4.0, b[1]], [b[0], b[1] - 4.0, b[0], b[1] + 4.0]], 1.2, st);
                        d.tri([b[0] + 4.5, b[1]], 1.6, 1.0, st);
                        d.tri([b[0] - 4.5, b[1]], 1.6, -1.0, st);
                        d.poly(&[[b[0], b[1] - 5.8], [b[0] - 1.6, b[1] - 3.4], [b[0] + 1.6, b[1] - 3.4]], st);
                        d.poly(&[[b[0], b[1] + 5.8], [b[0] - 1.6, b[1] + 3.4], [b[0] + 1.6, b[1] + 3.4]], st);
                    }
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
                // the name sits to the left of the button, on a dark pill so it reads over the scene
                let nm = ["Zoom", "Pan", "Camera", if self.view.ortho { "Ortho" } else { "Persp" }][j as usize];
                let nw = nm.len() as f32 * 6.0 + 12.0;
                d.rect([b[0] - 13.0 - nw, b[1] - 8.0, nw, 16.0], 4.0, ca(0x1c1c1c, 0.8));
                d.text(b[0] - 13.0 - nw / 2.0, b[1], nm, 10.0, c(0xdddddd), 1);
                d.tip([b[0] - 9.0, b[1] - 9.0, 18.0, 18.0], ["Zoom (drag)", "Pan (drag)", "Camera View", "Perspective / Orthographic"][j as usize]);
            }
        }
        // left toolbar: every tool is its icon and its name
        let rowh = 26.0;
        let n = if self.sculpt { BRUSHES.len() } else { TOOLS.len() };
        let cols = [0xf2c46a, 0xf0705a, 0xf5d442, 0x7fd4ee, 0xe8a04c];
        d.rect([x + 4.0, y + hh + 4.0, tbw - 8.0, n as f32 * rowh + 8.0], 4.0, c(0x222222));
        for k in 0..n {
            let br = [x + 8.0, y + hh + 8.0 + k as f32 * rowh, tbw - 16.0, rowh - 2.0];
            // The first row is the select button: it shows (and uses) the select tool picked last; hold it for the list.
            let grp = !self.sculpt && TOOLS[k].0 == 0;
            let sid = if is_sel_tool(self.tool) { self.tool } else { self.sel_grp };
            let (on, name) = if self.sculpt {
                (self.brush == k, BRUSHES[k])
            } else if grp {
                (is_sel_tool(self.tool), SEL_TOOLS.iter().find(|t| t.0 == sid).map_or("Select", |t| t.1))
            } else {
                (self.tool == TOOLS[k].0, TOOLS[k].1)
            };
            if on {
                d.rect(br, 3.0, c(0x3d6fe0));
            } else if self.hov(br) {
                d.rect(br, 3.0, c(0x2f2f2f));
            }
            let m = [br[0] + 13.0, br[1] + br[3] / 2.0];
            let col = if on { c(0xffffff) } else { c(cols[k % cols.len()]) };
            if self.sculpt {
                brush_icon(d, k, m, col);
            } else {
                tool_icon(d, if grp { sid } else { TOOLS[k].0 }, m, col);
            }
            d.text(br[0] + 29.0, br[1] + br[3] / 2.0, name, 10.5, if on { c(0xffffff) } else { c(0xdddddd) }, 0);
            if grp {
                // Blender's mark for a button that holds more tools, and where its list opens.
                let (cx_, cy_) = (br[0] + br[2] - 2.0, br[1] + br[3] - 2.0);
                d.poly(&[[cx_, cy_ - 4.0], [cx_, cy_], [cx_ - 4.0, cy_]], if on { c(0xffffff) } else { c(0x9a9a9a) });
                d.tip(br, "Select tools: hold to choose Select, Select Box, Select Circle, Select Lasso (W cycles)");
                self.sel_row = br;
            }
            d.hit(br, if self.sculpt { Act::Brush(k) } else if grp { Act::SelGrp } else { Act::Tool(TOOLS[k].0) });
        }
        // header
        d.rect([x, y, w, 26.0], 5.0, c(0x1d1d1d));
        let wide = w > 760.0; // below this the names would collide with the left side of the header; tooltips still name the buttons
        let lab = |s: &'static str| -> &'static str { if wide { s } else { "" } };
        let shades: [(&'static str, &'static str, fn(&mut Dl, [f32; 2], Hsla)); 4] = [("Wire", "Wireframe (Shift Z)", icon_wire), ("Solid", "Solid", icon_solid), ("Material", "Material Preview", icon_material), ("Render", "Rendered", icon_render)];
        let toggles: [(&'static str, &'static str, fn(&mut Dl, [f32; 2], Hsla), u8, bool); 3] = [
            ("X-Ray", "X-Ray (Alt Z)", icon_xray, 0, self.view.xray),
            ("Overlays", "Overlays", icon_overlays, 1, self.view.overlays),
            ("Gizmo", "Gizmo", icon_gizmo, 2, self.view.gizmo),
        ];
        // The right side is placed first, so the left side knows how much room it has.
        let rw: f32 = shades.iter().map(|s| Self::ibtn_w(lab(s.0)) + 3.0).sum::<f32>() + toggles.iter().map(|t| Self::ibtn_w(lab(t.0)) + 3.0).sum::<f32>() + 8.0;
        let mut rx = x + w - 6.0 - rw;
        let right0 = rx;
        for (label, tip, icon, k, on) in toggles {
            rx = self.ibtn(d, rx, y + 5.0, lab(label), tip, Act::Vtog(k), on, icon);
        }
        rx += 8.0;
        for (i, (label, tip, icon)) in shades.into_iter().enumerate() {
            rx = self.ibtn(d, rx, y + 5.0, lab(label), tip, Act::Shade(i), self.view.shading == i, icon);
        }
        let mut hx = x + 6.0;
        let mode = if self.edit { "Edit Mode" } else if self.sculpt { "Sculpt Mode" } else { "Object Mode" };
        let mw = mode.len() as f32 * 6.2 + 22.0;
        d.rect([hx, y + 5.0, mw, 16.0], 3.0, if self.menu.map(|m| m.0) == Some(10) { c(0x3d6fe0) } else if self.hov([hx, y + 5.0, mw, 16.0]) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(hx + 8.0, y + 13.0, mode, 10.0, c(0xdddddd), 0);
        d.chevron([hx + mw - 8.0, y + 13.0]);
        d.hit([hx, y + 5.0, mw, 16.0], Act::Menu(10, hx, y + 24.0));
        d.tip([hx, y + 5.0, mw, 16.0], "Interaction Mode (Tab)");
        hx += mw + 6.0;
        if self.edit {
            for (i, (n, m)) in [("Vert", SelectMode::Vertex), ("Edge", SelectMode::Edge), ("Face", SelectMode::Face)].into_iter().enumerate() {
                hx = self.hbtn(d, hx, y + 5.0, n, Act::Cmd(Cmd::SelMode(i as u8)), self.ed.mode == m);
            }
            hx += 4.0;
        }
        for (id, n) in [(11, "View"), (12, "Select"), (13, "Add"), (14, "Object")] {
            if hx + n.len() as f32 * 6.4 + 14.0 > right0 - 80.0 {
                break;
            }
            hx = self.hmenu(d, hx, y + 5.0, n, id);
        }
        hx += 6.0;
        let sl = if hx + 70.0 < right0 { "Snap" } else { "" };
        if hx + Self::ibtn_w(sl) < right0 {
            let _ = self.ibtn(d, hx, y + 5.0, sl, "Snap (Shift Tab)", Act::Cmd(Cmd::Snap), self.snap, icon_snap);
        }
        // second header row (sculpt only): the brush and its two settings
        if self.sculpt {
            let y2 = y + 26.0;
            let mut bx = x + 8.0;
            d.text(bx, y2 + 8.0, &format!("Brush: {}", BRUSHES[self.brush.min(3)]), 10.0, c(0xdddddd), 0);
            bx += 130.0;
            for (name, key, def, lo, hi, dec) in [("Size", "brush_size", 100.0, 5.0, 250.0, 0u8), ("Strength", "brush_str", 0.5, 0.0, 1.0, 3u8)] {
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
        } else if matches!(self.tool, 9..=11) {
            // Select Box / Circle / Lasso settings, like Blender's tool header: how the result joins the selection, then the circle's radius.
            let y2 = y + 26.0;
            let mut bx = x + 8.0;
            for (name, op, tip) in [("Set", SelOp::Set, "A new selection replaces the old one"), ("Extend", SelOp::Extend, "Add to the selection (Shift)"), ("Subtract", SelOp::Subtract, "Take out of the selection (Ctrl)"), ("Intersect", SelOp::Intersect, "Keep only what is in both the old selection and the new shape")] {
                let r = [bx, y2, name.len() as f32 * 6.2 + 16.0, 16.0];
                d.tip(r, tip);
                bx = self.hbtn(d, bx, y2, name, Act::SelOp(op), self.sel_op == op);
            }
            if self.tool == 10 {
                bx += 10.0;
                if bx + 150.0 < x + w - 6.0 {
                    let sr = [bx, y2, 144.0, 16.0];
                    let v = self.circle_radius();
                    d.rect(sr, 3.0, c(0x2b2b2b));
                    d.rect([sr[0], sr[1], sr[2] * ((v - CIRCLE_R.0) / (CIRCLE_R.1 - CIRCLE_R.0)).clamp(0.0, 1.0), 16.0], 3.0, c(0x3d6fe0));
                    d.text(sr[0] + 6.0, y2 + 8.0, "Radius", 9.5, c(0xdddddd), 0);
                    d.text(sr[0] + sr[2] - 6.0, y2 + 8.0, &format!("{v:.0}"), 9.5, c(0xdddddd), 2);
                    d.hit(sr, Act::Slide("circle_r", CIRCLE_R.0, CIRCLE_R.1, 0, sr[0], sr[2]));
                    d.tip(sr, "Radius of the selection circle (mouse wheel while dragging)");
                }
            }
        }
    }
}
