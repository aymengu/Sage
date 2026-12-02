//! Window chrome: header, menus, shelf, outliner, overlays.

use crate::prelude::*;

impl Blender {
    pub(crate) fn hbtn(&self, d: &mut Dl, x: f32, y: f32, s: &str, a: Act, on: bool) -> f32 {
        let w = s.len() as f32 * 6.2 + 16.0;
        let r = [x, y, w, 16.0];
        let hv = self.hov(r);
        d.rect(r, 3.0, if on { c(0x3d6fe0) } else if hv { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(x + w / 2.0, y + 8.0, s, 10.0, c(0xdddddd), 1);
        d.hit(r, a);
        x + w + 3.0
    }

    pub(crate) fn hmenu(&self, d: &mut Dl, x: f32, y: f32, s: &str, id: usize) -> f32 {
        let w = s.len() as f32 * 6.4 + 14.0;
        let r = [x, y, w, 16.0];
        if self.menu.map(|m| m.0) == Some(id) {
            d.rect(r, 3.0, c(0x3d6fe0));
        } else if self.hov(r) {
            d.rect(r, 3.0, c(0x2f2f2f));
        }
        d.text(x + w / 2.0, y + 8.0, s, 10.5, c(0xe0e0e0), 1);
        d.hit(r, Act::Menu(id, x, y + 18.0));
        x + w + 2.0
    }

    pub(crate) fn build(&mut self, w: f32, h: f32) -> Dl {
        let mut d = Dl::new();
        d.rect([0.0, 0.0, w, h], 0.0, c(0x181818));
        // menu bar + workspace tabs
        d.ring([14.0, 13.0], 5.0, 1.6, c(0xf5792a));
        d.circle([15.0, 14.0], 2.0, c(0xf5792a));
        let mut x = 28.0;
        for (i, n) in ["File", "Edit", "Render", "Window", "Help"].iter().enumerate() {
            x = self.hmenu(&mut d, x, 5.0, n, i);
        }
        d.line([x + 8.0, 7.0], [x + 8.0, 19.0], 1.0, c(0x333333));
        x += 20.0;
        for (i, n) in TABS.iter().enumerate() {
            let tw = n.len() as f32 * 6.6 + 24.0;
            let r = [x, 5.0, tw, 17.0];
            d.rect(r, 3.0, if self.tab == i { c(0x3b3b3b) } else if self.hov(r) { c(0x2a2a2a) } else { c(0x242424) });
            d.text(x + tw / 2.0, 13.5, n, 10.5, if self.tab == i { c(0xf0f0f0) } else { c(0xbdbdbd) }, 1);
            d.hit(r, Act::Tab(i));
            x += tw + 4.0;
        }
        d.text(x + 8.0, 13.0, "+", 14.0, c(0xcfcfcf), 1);
        d.rect([w - 214.0, 6.0, 100.0, 15.0], 3.0, c(0x2b2b2b));
        d.text(w - 208.0, 13.5, "Scene", 9.5, c(0xd0d0d0), 0);
        d.rect([w - 108.0, 6.0, 100.0, 15.0], 3.0, c(0x2b2b2b));
        d.text(w - 102.0, 13.5, "ViewLayer", 9.5, c(0xd0d0d0), 0);
        // shelf row
        self.shelf_row(&mut d, [4.0, 27.0, w - 8.0, 16.0]);
        // regions
        let top = 48.0;
        let bottom = h - 22.0;
        let tl_h = (h * 0.24).clamp(100.0, 190.0);
        let has_tl = matches!(self.tab, 0 | 4);
        let body_b = if has_tl { bottom - tl_h - 4.0 } else { bottom };
        let (ow, pw) = (240.0_f32.min(w * 0.2), 270.0_f32.min(w * 0.22));
        let mut out_r = [4.0, top, ow, body_b - top];
        let prop_r = [w - 4.0 - pw, top, pw, body_b - top];
        let vx = out_r[0] + ow + 5.0;
        let mut vp_r = [vx, top, prop_r[0] - 5.0 - vx, body_b - top];
        let tl_r = [4.0, body_b + 4.0, w - 8.0, tl_h];
        let mut img_r = [0.0; 4];
        let mut node_r = [0.0; 4];
        match self.tab {
            3 => {
                let sp = top + (body_b - top) * 0.44;
                out_r[3] = sp - 2.5 - top;
                img_r = [out_r[0], sp + 2.5, out_r[2], body_b - sp - 2.5];
                let vb = top + (body_b - top) * 0.46;
                node_r = [vp_r[0], vb + 5.0, vp_r[2], body_b - vb - 5.0];
                vp_r[3] = vb - top;
            }
            4 => {
                img_r = [out_r[0], top, vp_r[0] + vp_r[2] - out_r[0], body_b - top];
                out_r = [0.0; 4];
            }
            _ => {}
        }
        let mut panels: Vec<R4> = vec![prop_r];
        match self.tab {
            4 => panels.extend([img_r, tl_r]),
            3 => panels.extend([out_r, img_r, vp_r, node_r]),
            1 | 2 => panels.extend([out_r, vp_r]),
            _ => panels.extend([out_r, vp_r, tl_r]),
        }
        for r in panels {
            d.rect(r, 5.0, c(0x1d1d1d));
        }
        self.vp = None;
        if self.tab == 4 {
            self.image_editor(&mut d, img_r, true);
        } else {
            self.outliner(&mut d, out_r);
            self.viewport(&mut d, vp_r);
            if self.tab == 3 {
                self.image_editor(&mut d, img_r, false);
                self.node_editor(&mut d, node_r);
            }
        }
        self.props(&mut d, prop_r);
        if has_tl {
            self.timeline(&mut d, tl_r);
        }
        // status bar
        d.rect([0.0, bottom + 3.0, w, h - bottom - 3.0], 0.0, c(0x1b1b1b));
        let hints = match self.tab { 2 => ["Sculpt", "Rotate View", "Options"], 3 => ["Select", "Pan View", "Select"], 4 => ["Sample Color", "Pan View", "Sample Color"], _ => ["Select", "Rotate View", "Options"] };
        let mut hx = 14.0;
        for hn in hints {
            d.frame([hx - 3.0, h - 17.0, 6.0, 10.0], 3.0, 1.0, c(0xaaaaaa));
            d.text(hx + 7.0, h - 11.5, hn, 9.5, c(0xbbbbbb), 0);
            hx += 28.0 + hn.len() as f32 * 5.6;
        }
        let k = self.frame - 1;
        d.text(w - 10.0, h - 11.5, &format!("Time: 00:{:02}+{} (frame {}/250)  |  Memory: -  |  6.0", k / 24, k % 24, self.frame), 9.5, c(0xc4c4c4), 2);
        // overlay layer
        d.li = 1;
        self.overlays(&mut d, w, h);
        d
    }

    pub(crate) fn shelf_row(&mut self, d: &mut Dl, r: R4) {
        d.rect(r, 3.0, c(0x1d1d1d));
        d.rect([r[0] + 5.0, r[1] + 2.0, 12.0, 12.0], 3.0, c(0x2b2b2b));
        d.ring([r[0] + 11.0, r[1] + 8.0], 2.6, 1.0, c(0xdddddd));
        let mut x = r[0] + 24.0;
        for (i, n) in ["General", "View", "Custom"].iter().enumerate() {
            let tw = n.len() as f32 * 5.4 + 18.0;
            let tr = [x, r[1] + 2.0, tw, 12.0];
            let on = self.shelf == i;
            d.rect(tr, 3.0, if on { c(0x3d3d3d) } else if self.hov(tr) { c(0x2c2c2c) } else { c(0x232323) });
            if on {
                d.line([tr[0], tr[1] + 12.0], [tr[0] + tw, tr[1] + 12.0], 1.0, c(0x3d6fe0));
            }
            d.text(x + tw / 2.0, r[1] + 8.5, n, 9.0, if on { c(0xffffff) } else { c(0xaaaaaa) }, 1);
            d.hit(tr, Act::ShelfTab(i));
            x += tw + 2.0;
        }
        x += 10.0;
        d.line([x, r[1] + 3.0], [x, r[1] + 13.0], 1.0, c(0x333333));
        x += 10.0;
        match self.shelf {
            0 => {
                let cols = [0xf2c46a, 0xf0705a, 0x6fd0f0, 0x8cd860, 0xf0a050, 0xc0a0f0];
                for i in 0..6usize {
                    let br = [x + i as f32 * 20.0, r[1] + 1.0, 18.0, 14.0];
                    if self.tool == i {
                        d.rect(br, 3.0, c(0x3a3a3a));
                    } else if self.hov(br) {
                        d.rect(br, 3.0, c(0x2c2c2c));
                    }
                    tool_icon(d, i, [br[0] + 9.0, br[1] + 7.0], if self.tool == i { c(0xffffff) } else { c(cols[i]) });
                    d.hit(br, Act::Tool(i));
                }
            }
            1 => {
                for (k, n) in ["X-Ray", "Overlays", "Gizmo"].iter().enumerate() {
                    let on = [self.view.xray, self.view.overlays, self.view.gizmo][k];
                    x = self.hbtn(d, x, r[1] + 0.0, n, Act::Vtog(k as u8), on);
                }
            }
            _ => d.text(x, r[1] + 8.0, "Empty shelf", 9.0, c(0x777777), 0),
        }
        d.text(r[0] + r[2] - 28.0, r[1] + 8.0, &format!("{}/100", [6, 3, 0][self.shelf.min(2)]), 9.0, c(0x888888), 2);
        d.frame([r[0] + r[2] - 20.0, r[1] + 2.0, 14.0, 12.0], 3.0, 1.0, c(0x555555));
        d.text(r[0] + r[2] - 13.0, r[1] + 8.0, "+", 11.0, c(0xcccccc), 1);
    }

    pub(crate) fn outliner(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, _] = r;
        d.rect([x + 6.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 34.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 64.0, y + 4.0, (w - 140.0).max(30.0), 16.0], 3.0, c(0x2b2b2b));
        d.text(x + 86.0, y + 12.0, "Search...", 9.5, c(0x6d6d6d), 0);
        d.rect([x + w - 52.0, y + 4.0, 24.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + w - 24.0, y + 4.0, 18.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + 14.0, y + 29.0, 10.0, 8.0], 1.0, c(0xf0d070));
        d.text(x + 30.0, y + 33.0, "Collection", 11.0, c(0xd6d6d6), 0);
        let rows = self.outliner_rows();
        for (k, i) in rows.into_iter().enumerate() {
            let yy = y + 50.0 + 17.0 * k as f32;
            let row = [x + 2.0, yy - 8.0, w - 4.0, 16.0];
            if self.sel == Some(i) {
                d.rect(row, 2.0, c(0x4a3b2f));
            } else if self.hov(row) {
                d.rect(row, 2.0, c(0x252525));
            }
            d.hit(row, Act::Sel(i));
            let ic = [x + 28.0, yy];
            let oc = c(0xe8a04c);
            // The icon follows what the document says the object IS, not which slot it sits in.
            match self.proj.doc().object(self.objs[i]).map(|o| &o.kind) {
                Some(ObjectKind::Camera(_)) => {
                    d.frame([ic[0] - 3.0, ic[1] - 2.5, 6.0, 5.0], 0.5, 1.2, oc);
                }
                Some(ObjectKind::Light(_)) => d.ring(ic, 3.0, 1.2, oc),
                _ => d.frame([ic[0] - 3.0, ic[1] - 3.0, 6.0, 6.0], 0.5, 1.2, oc),
            }
            let col = if self.is_hidden(i) { c(0x6a6a6a) } else if self.sel == Some(i) { c(0xe8a04c) } else { c(0xd6d6d6) };
            let label = match &self.rename {
                Some((s, buf)) if *s == i => format!("{buf}|"),
                _ => self.obj_name(i),
            };
            d.text(x + 38.0, yy, &label, 10.5, col, 0);
            let ex = x + w - 22.0;
            let ec = if self.is_hidden(i) { c(0x5a5a5a) } else { c(0xd0d0d0) };
            d.ring([ex, yy], 3.2, 1.0, ec);
            d.circle([ex, yy], 1.3, ec);
            d.hit([ex - 8.0, yy - 8.0, 16.0, 16.0], Act::Eye(i));
        }
    }

    // ───────────────────────── overlays (menus, dropdowns, toast, help) ─────────────────────────
    pub(crate) fn overlays(&mut self, d: &mut Dl, w: f32, h: f32) {
        if self.menu.is_some() || self.dd.is_some() || self.help {
            d.hit([0.0, 0.0, w, h], Act::CloseMenu);
        }
        if let Some((id, mx, my)) = self.menu {
            let items = menu_items(id);
            let r = [mx.min(w - 200.0), my, 196.0, items.len() as f32 * 20.0 + 8.0];
            d.rect(r, 5.0, c(0x1b1b1b));
            d.frame(r, 5.0, 1.0, c(0x3d3d3d));
            for (i, (n, k, cmd)) in items.iter().enumerate() {
                let ir = [r[0] + 4.0, r[1] + 4.0 + i as f32 * 20.0, r[2] - 8.0, 20.0];
                let hv = self.hov(ir);
                if hv {
                    d.rect(ir, 3.0, c(0x3d6fe0));
                }
                d.text(ir[0] + 10.0, ir[1] + 10.0, n, 10.5, if hv { c(0xffffff) } else { c(0xe4e4e4) }, 0);
                d.text(ir[0] + ir[2] - 8.0, ir[1] + 10.0, k, 9.0, if hv { c(0xd6e0ff) } else { c(0x8c8c8c) }, 2);
                d.hit(ir, Act::Cmd(*cmd));
            }
        }
        if let Some((key, opts, anchor)) = self.dd {
            let r = [anchor[0], anchor[1] + anchor[3] + 2.0, anchor[2].max(150.0), opts.len() as f32 * 19.0 + 6.0];
            d.rect(r, 4.0, c(0x1b1b1b));
            d.frame(r, 4.0, 1.0, c(0x3d3d3d));
            let cur = self.gv(key, 0.0) as usize;
            for (i, o) in opts.iter().enumerate() {
                let ir = [r[0] + 3.0, r[1] + 3.0 + i as f32 * 19.0, r[2] - 6.0, 19.0];
                if self.hov(ir) {
                    d.rect(ir, 3.0, c(0x3d6fe0));
                }
                d.text(ir[0] + 8.0, ir[1] + 9.5, o, 10.0, if i == cur { c(0x8fb0ff) } else { c(0xe4e4e4) }, 0);
                d.hit(ir, Act::Set(key, i));
            }
        }
        if self.help {
            let rows = [
                ("G / R / S", "Grab / rotate / scale (X Y Z axis)"), ("Tab", "Toggle Edit Mode / next object"), ("A · Alt A", "Select all / none (edit)"), ("1 · 2 · 3", "Vertex / edge / face select (edit)"),
                ("O", "Proportional editing (edit)"), ("X / Del", "Delete"), ("H · Alt H · Shift H", "Hide · unhide · hide unselected"),
                ("1 3 7 (Ctrl) · 5 · 0", "Front / right / top · ortho · camera (1 3: not in edit)"), (". · Home", "Frame selected · reset view"),
                ("Shift Z · Alt Z", "Wireframe · X-Ray"), ("Space · Shift Space", "Play · play reverse"), ("[ ]  ·  Up / Down", "Step 1 · jump 10 frames"),
                ("I", "Insert / remove keyframe"), ("Q", "Cycle tool"), ("Shift Tab", "Toggle snap"), ("Ctrl Z · Ctrl Shift Z", "Undo · redo"), ("Shift E", "Crease selected edges (edit)"), ("E · I · Ctrl B · Ctrl R", "Extrude · inset · bevel · loop cut (edit)"), ("Shift L · Ctrl L", "Select edge loop · select linked (edit)"),
                ("Ctrl S / O / N", "Save / open / new"), ("F12", "Render image"), ("Ctrl PgUp / PgDn", "Switch workspace"), ("F1 · ?", "This window"),
                ("MMB / Alt+LMB", "Orbit (Shift pan, Ctrl zoom)"), ("Wheel", "Zoom (Ctrl/Shift pan, Alt scrub)"),
            ];
            let r = [w / 2.0 - 230.0, h / 2.0 - (rows.len() as f32 * 9.0 + 24.0), 460.0, rows.len() as f32 * 18.0 + 40.0];
            d.rect(r, 6.0, c(0x1b1b1b));
            d.frame(r, 6.0, 1.0, c(0x3d3d3d));
            d.text(r[0] + 16.0, r[1] + 16.0, "Keyboard shortcuts  (click to close)", 11.0, c(0xffffff), 0);
            for (i, (k, v)) in rows.iter().enumerate() {
                let yy = r[1] + 38.0 + i as f32 * 18.0;
                d.text(r[0] + 16.0, yy, k, 10.0, c(0x8fb0ff), 0);
                d.text(r[0] + 190.0, yy, v, 10.0, c(0xe4e4e4), 0);
            }
        }
        if let Some((m, t)) = &self.toast {
            let a = (1.8 - t.elapsed().as_secs_f32()).clamp(0.0, 0.3) / 0.3;
            let tw = m.len() as f32 * 6.4 + 28.0;
            let r = [w / 2.0 - tw / 2.0, h - 52.0, tw, 24.0];
            d.rect(r, 5.0, Hsla { a, ..c(0x1b1b1b) });
            d.frame(r, 5.0, 1.0, Hsla { a, ..c(0x3d3d3d) });
            d.text(w / 2.0, h - 40.0, m, 11.0, Hsla { a, ..c(0xe4e4e4) }, 1);
        }
    }
}

pub(crate) fn menu_items(id: usize) -> Vec<(&'static str, &'static str, Cmd)> {
    match id {
        0 => vec![("New / Reset Scene", "Ctrl N", Cmd::New), ("Save", "Ctrl S", Cmd::Save), ("Open Saved", "Ctrl O", Cmd::Open), ("Import OBJ / JSON...", "", Cmd::ImportObj), ("Edit Imported Model", "", Cmd::EditImported), ("Test World (patches)", "", Cmd::TestWorld), ("Clear Imported", "", Cmd::ClearImport), ("Quit", "", Cmd::Quit)],
        1 => vec![("Undo", "Ctrl Z", Cmd::Undo), ("Redo", "Ctrl Shift Z", Cmd::Redo), ("Hide Selected", "H", Cmd::HideSel), ("Hide Unselected", "Shift H", Cmd::HideUns), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Deselect All", "Alt A", Cmd::Deselect), ("Select Edge Loop", "Shift L", Cmd::SelLoop), ("Select Linked", "Ctrl L", Cmd::SelLinked), ("Crease +0.1", "Ctrl E", Cmd::CreaseUp), ("Crease -0.1", "Ctrl Shift E", Cmd::CreaseDown), ("Select Edge Ring", "Ctrl Shift L", Cmd::SelRing), ("Select Face Loop", "", Cmd::SelFaceLoop), ("Merge by Distance", "Shift M", Cmd::MergeDist), ("Select More", "Ctrl +", Cmd::SelMore), ("Select Less", "Ctrl -", Cmd::SelLess), ("Restore Deleted", "", Cmd::Restore), ("Extrude", "E", Cmd::Extrude), ("Inset Faces", "I", Cmd::Inset), ("Bevel Edges", "Ctrl B", Cmd::Bevel), ("Loop Cut", "Ctrl R", Cmd::LoopCut), ("Edge Slide", "T", Cmd::EdgeSlide)],
        2 => vec![("Render Image", "F12", Cmd::Render), ("Jump to Start", "", Cmd::Start), ("Jump to End", "", Cmd::End), ("Play / Pause", "Space", Cmd::Play)],
        3 => vec![("Wireframe", "Shift Z", Cmd::Wire), ("X-Ray", "Alt Z", Cmd::Xray), ("Overlays", "Shift Alt Z", Cmd::Overlays), ("Gizmo", "", Cmd::Gizmo), ("Patch Surface", "Shift P", Cmd::PatchSurface), ("Reset View", "Home", Cmd::ResetView)],
        4 => vec![("Keyboard Shortcuts", "F1", Cmd::Help)],
        10 => vec![("Object Mode", "Tab", Cmd::ModeObject), ("Edit Mode", "Tab", Cmd::ModeEdit), ("Sculpt Mode", "", Cmd::ModeSculpt)],
        11 => vec![("Solid / Wireframe", "Shift Z", Cmd::Wire), ("X-Ray", "Alt Z", Cmd::Xray), ("Overlays", "", Cmd::Overlays), ("Gizmo", "", Cmd::Gizmo), ("Patch Surface", "Shift P", Cmd::PatchSurface), ("Frame Selected", ".", Cmd::Frame), ("Reset View", "Home", Cmd::ResetView)],
        12 => vec![("Camera", "", Cmd::SelObj(0)), ("Cube", "", Cmd::SelObj(1)), ("Light", "", Cmd::SelObj(2)), ("Next", "Tab", Cmd::SelNext), ("None", "Alt A", Cmd::Deselect)],
        13 => vec![("Camera", "", Cmd::AddObj(0)), ("Cube", "", Cmd::AddObj(1)), ("Light", "", Cmd::AddObj(2))],
        _ => vec![("Hide", "H", Cmd::HideSel), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Delete", "X", Cmd::Del), ("Clear Location", "Alt G", Cmd::ClearLoc), ("Clear Rotation", "Alt R", Cmd::ClearRot), ("Clear Scale", "Alt S", Cmd::ClearScl), ("Snap On / Off", "Shift Tab", Cmd::Snap)],
    }
}
