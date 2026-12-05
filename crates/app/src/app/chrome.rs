//! Window chrome: menu bar, outliner, status bar, overlays (menus, tooltips, help).

use crate::prelude::*;

/// Menu id of the Merge popup (M). The menu bar and header menus use the ids 0-14.
pub(crate) const MERGE_MENU: usize = 20;
/// Longest file name shown in File > Open Recent (the menu is 196 units wide).
const RECENT_NAME_MAX: usize = 24;
/// The Merge popup's items (Blender's): name, the letter that runs it, the command. By Distance comes last, after a line.
pub(crate) const MERGE_ITEMS: [(&str, char, Cmd); 6] = [
    ("At Center", 'c', Cmd::MergeCenter),
    ("At Cursor", 'u', Cmd::MergeCursor),
    ("Collapse", 'o', Cmd::MergeCollapse),
    ("At First", 'f', Cmd::MergeFirst),
    ("At Last", 'l', Cmd::MergeLast),
    ("By Distance", 'b', Cmd::MergeDist),
];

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

    /// Width of an icon button with an optional name next to the icon.
    pub(crate) fn ibtn_w(label: &str) -> f32 {
        if label.is_empty() { 22.0 } else { 26.0 + label.len() as f32 * 6.0 }
    }

    /// An icon button: the icon, and its name beside it when `label` is not empty. The name is also
    /// the hover tooltip, so a button that is shown without it (narrow window) is still named.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ibtn(&self, d: &mut Dl, x: f32, y: f32, label: &str, tip: &str, a: Act, on: bool, icon: fn(&mut Dl, [f32; 2], Hsla)) -> f32 {
        let w = Self::ibtn_w(label);
        let r = [x, y, w, 16.0];
        d.rect(r, 3.0, if on { c(0x3d6fe0) } else if self.hov(r) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        let col = if on { c(0xffffff) } else { c(0xcfcfcf) };
        icon(d, [x + 11.0, y + 8.0], col);
        if !label.is_empty() {
            d.text(x + 21.0, y + 8.0, label, 10.0, col, 0);
        }
        d.hit(r, a);
        d.tip(r, tip);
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
        // regions
        let top = 30.0;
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
        let hints = match self.tab { 2 => [("LMB", "Sculpt"), ("MMB", "Rotate View"), ("F1", "Help")], 3 => [("LMB", "Select"), ("MMB", "Pan View"), ("F1", "Help")], 4 => [("LMB", "Sample Color"), ("MMB", "Pan View"), ("F1", "Help")], _ => [("LMB", "Select"), ("MMB", "Rotate View"), ("F1", "Help")] };
        let mut hx = 12.0;
        for (key, what) in hints {
            d.text(hx, h - 11.5, key, 10.0, c(0x8fb0ff), 0);
            d.text(hx + key.len() as f32 * 6.2 + 6.0, h - 11.5, what, 10.0, c(0xbbbbbb), 0);
            hx += 24.0 + (key.len() + what.len()) as f32 * 6.0;
        }
        let k = self.frame - 1;
        d.text(w - 10.0, h - 11.5, &format!("Time {:02}:{:02}   Frame {} / 250", k / 24, k % 24, self.frame), 10.0, c(0xc4c4c4), 2);
        // overlay layer
        d.li = 1;
        self.overlays(&mut d, w, h);
        self.sel_flyout(&mut d);
        self.live_panel(&mut d, w, h);
        d
    }

    pub(crate) fn outliner(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        d.text(x + 10.0, y + 14.0, "Outliner", 10.0, c(0x9a9a9a), 0);
        d.rect([x + 8.0, y + 31.0, 10.0, 8.0], 1.0, c(0xf0d070));
        d.text(x + 24.0, y + 35.0, "Collection", 11.0, c(0xd6d6d6), 0);
        if matches!(self.drag, Some(Drag::Row(i)) if self.mv >= 4.0 && self.drop_target(i, self.mouse) == Some(None)) {
            d.frame([x + 2.0, y + 24.0, w - 4.0, 18.0], 2.0, 1.2, c(0x3d6fe0));
        }
        self.out_rect = Some(r);
        let rows = self.outliner_rows();
        self.out_scroll = self.out_scroll.min(rows.len().saturating_sub(self.out_capacity().max(1)));
        let dragging = match self.drag {
            Some(Drag::Row(i)) if self.mv >= 4.0 => Some((i, self.drop_target(i, self.mouse))),
            _ => None,
        };
        for (k, (i, depth)) in rows.iter().copied().skip(self.out_scroll).enumerate() {
            let yy = y + 52.0 + 18.0 * k as f32;
            if yy + 9.0 > y + h {
                break;
            }
            let ind = 12.0 * depth as f32;
            let row = [x + 2.0, yy - 9.0, w - 4.0, 18.0];
            if dragging.is_some_and(|(_, t)| t == Some(Some(i))) {
                d.frame(row, 2.0, 1.2, c(0x3d6fe0));
            }
            if self.is_sel(i) {
                d.rect(row, 2.0, c(0x4a3b2f));
            } else if self.hov(row) {
                d.rect(row, 2.0, c(0x252525));
            }
            d.hit(row, Act::Sel(i));
            if self.has_children(i) {
                let folded = self.collapsed.contains(&self.objs[i]);
                let fr = [x + 6.0 + ind, yy - 8.0, 14.0, 16.0];
                d.tri([fr[0] + 7.0, yy], 3.0, if folded { 0.0 } else { 1.0 }, c(0xb0b0b0));
                d.hit(fr, Act::Fold(i));
            }
            let ic = [x + 24.0 + ind, yy];
            let oc = c(0xe8a04c);
            // The icon follows what the document says the object IS, not which slot it sits in.
            match self.proj.doc().object(self.objs[i]).map(|o| &o.kind) {
                Some(ObjectKind::Camera(_)) => {
                    d.frame([ic[0] - 4.5, ic[1] - 3.0, 7.0, 6.0], 1.0, 1.2, oc);
                    d.tri([ic[0] + 3.0, ic[1]], 2.2, -1.0, oc);
                }
                Some(ObjectKind::Light(_)) => {
                    d.ring(ic, 2.4, 1.2, oc);
                    for k in 0..8 {
                        let a = k as f32 / 8.0 * TAU;
                        d.line([ic[0] + a.cos() * 3.8, ic[1] + a.sin() * 3.8], [ic[0] + a.cos() * 5.6, ic[1] + a.sin() * 5.6], 1.0, oc);
                    }
                }
                _ => {
                    d.frame([ic[0] - 3.5, ic[1] - 3.5, 7.0, 7.0], 0.5, 1.2, oc);
                    d.line([ic[0] - 3.5, ic[1] - 1.0], [ic[0] + 3.5, ic[1] - 1.0], 1.0, oc);
                }
            }
            let col = if self.is_hidden(i) { c(0x6a6a6a) } else if self.is_sel(i) { c(0xe8a04c) } else { c(0xd6d6d6) };
            let label = match &self.rename {
                Some((s, buf)) if *s == i => format!("{buf}|"),
                _ => self.obj_name(i),
            };
            d.text(x + 38.0 + ind, yy, &label, 11.0, col, 0);
            let ex = x + w - 20.0;

            let ec = if self.is_hidden(i) { c(0x5a5a5a) } else { c(0xd0d0d0) };
            icon_eye(d, [ex, yy], !self.is_hidden(i), ec);
            let er = [ex - 9.0, yy - 9.0, 18.0, 18.0];
            d.hit(er, Act::Eye(i));
            d.tip(er, if self.is_hidden(i) { "Show" } else { "Hide" });
        }
    }

    /// The Merge popup (M in Edit Mode): the dropdown look of the menu bar (dark panel, thin frame, blue hover, grey
    /// letters on the right), a grey title, and a line above By Distance. With the mouse on no row, At Center
    /// is the lit one (Enter runs it).
    fn merge_popup(&self, d: &mut Dl, w: f32, h: f32, mx: f32, my: f32) {
        const ROW: f32 = 20.0;
        const TITLE: f32 = 22.0;
        const GAP: f32 = 7.0;
        const PAD: f32 = 4.0;
        let (pw, ph) = (156.0, PAD * 2.0 + TITLE + GAP + ROW * MERGE_ITEMS.len() as f32 + GAP);
        let r = [mx.min(w - pw - 4.0).max(4.0), my.min(h - ph - 4.0).max(4.0), pw, ph];
        d.rect(r, 5.0, c(0x1b1b1b));
        d.frame(r, 5.0, 1.0, c(0x3d3d3d));
        d.text(r[0] + 14.0, r[1] + PAD + TITLE / 2.0, "Merge", 10.0, c(0x9a9a9a), 0);
        let line = |d: &mut Dl, y: f32| d.line([r[0] + 8.0, y], [r[0] + pw - 8.0, y], 1.0, c(0x333333));
        line(d, r[1] + PAD + TITLE + GAP / 2.0);
        let mut y = r[1] + PAD + TITLE + GAP;
        let rows: Vec<R4> = MERGE_ITEMS
            .iter()
            .enumerate()
            .map(|(i, _)| {
                if i == MERGE_ITEMS.len() - 1 {
                    line(d, y + GAP / 2.0);
                    y += GAP;
                }
                let ir = [r[0] + PAD, y, pw - PAD * 2.0, ROW];
                y += ROW;
                ir
            })
            .collect();
        let any = rows.iter().any(|ir| self.hov(*ir));
        for (i, ((name, key, cmd), ir)) in MERGE_ITEMS.iter().zip(rows).enumerate() {
            let lit = self.hov(ir) || (!any && i == 0);
            if self.hov(ir) {
                d.rect(ir, 3.0, c(0x3d6fe0));
            } else if lit {
                d.rect(ir, 3.0, c(0x2f2f2f));
            }
            let hv = self.hov(ir);
            d.text(ir[0] + 10.0, ir[1] + ROW / 2.0, name, 10.5, if hv { c(0xffffff) } else { c(0xe4e4e4) }, 0);
            d.text(ir[0] + ir[2] - 8.0, ir[1] + ROW / 2.0, &key.to_ascii_uppercase().to_string(), 9.0, if hv { c(0xd6e0ff) } else { c(0x8c8c8c) }, 2);
            d.hit(ir, Act::Cmd(*cmd));
        }
    }

    // ───────────────────────── overlays (menus, dropdowns, toast, help) ─────────────────────────
    /// The list of select tools that opens beside the toolbar's select button when it is held: a dark panel like the
    /// menus, one row per tool with its icon, the row under the mouse in blue, the tool in use marked with a dot.
    pub(crate) fn sel_flyout(&self, d: &mut Dl) {
        if !self.fly {
            return;
        }
        let b = self.sel_row;
        let (fw, rh) = (138.0, 24.0);
        let panel = [b[0] + b[2] + 6.0, b[1] - 4.0, fw, rh * SEL_TOOLS.len() as f32 + 8.0];
        d.rect([panel[0] + 2.0, panel[1] + 3.0, panel[2], panel[3]], 5.0, ca(0x000000, 0.35));
        d.rect(panel, 5.0, c(0x1b1b1b));
        d.frame(panel, 5.0, 1.0, c(0x3d3d3d));
        d.hit(panel, Act::CloseMenu);
        for (k, (id, name)) in SEL_TOOLS.iter().enumerate() {
            let row = [panel[0] + 4.0, panel[1] + 4.0 + k as f32 * rh, fw - 8.0, rh - 2.0];
            let hov = self.hov(row);
            let on = self.tool == *id;
            if hov {
                d.rect(row, 3.0, c(0x3d6fe0));
            }
            let col = if hov || on { c(0xffffff) } else { c(0xdddddd) };
            tool_icon(d, *id, [row[0] + 14.0, row[1] + row[3] / 2.0], if hov { c(0xffffff) } else { c(0xf2c46a) });
            d.text(row[0] + 32.0, row[1] + row[3] / 2.0, name, 10.5, col, 0);
            if on {
                d.circle([row[0] + row[2] - 9.0, row[1] + row[3] / 2.0], 2.2, col);
            }
            d.hit(row, Act::SelPick(*id));
        }
    }

    /// The rows of a drop-down menu. The File menu gets the Open Recent entries (newest first, the file name only, long names
    /// cut) right under "Open...".
    fn menu_rows(&self, id: usize) -> Vec<(String, &'static str, Cmd)> {
        let mut rows: Vec<(String, &'static str, Cmd)> = menu_items(id).into_iter().map(|(n, k, c)| (n.to_string(), k, c)).collect();
        if id == 0 {
            let at = rows.iter().position(|r| matches!(r.2, Cmd::Open)).map_or(rows.len(), |i| i + 1);
            let recent = self.recent.paths().iter().enumerate().map(|(i, p)| {
                let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
                let name = if name.chars().count() > RECENT_NAME_MAX { format!("{}...", name.chars().take(RECENT_NAME_MAX - 3).collect::<String>()) } else { name };
                (format!("   {name}"), "", Cmd::OpenRecent(i))
            });
            rows.splice(at..at, recent);
        }
        rows
    }

    pub(crate) fn overlays(&mut self, d: &mut Dl, w: f32, h: f32) {
        if self.menu.is_some() || self.help {
            d.hit([0.0, 0.0, w, h], Act::CloseMenu);
        }
        if let Some((MERGE_MENU, mx, my)) = self.menu {
            self.merge_popup(d, w, h, mx, my);
        } else if let Some((id, mx, my)) = self.menu {
            let items = self.menu_rows(id);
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
        if self.help {
            let rows = [
                ("G / R / S", "Grab / rotate / scale (X Y Z axis)"), ("Tab", "Toggle Edit Mode / next object"), ("A · Alt A", "Select all / none (edit)"), ("1 · 2 · 3", "Vertex / edge / face select (edit)"),
                ("O", "Proportional editing (edit)"), ("X / Del", "Delete"), ("H · Alt H · Shift H", "Hide · unhide · hide unselected"),
                ("1 3 7 (Ctrl) · 5 · 0", "Front / right / top · ortho · camera (1 3: not in edit)"), (". · Mouse 4 · Home", "Frame selected (the picked points in edit) · reset view"),
                ("Shift Z · Alt Z", "Wireframe · X-Ray"), ("Space · Shift Space", "Play · play reverse"), ("[ ]  ·  Up / Down", "Step 1 · jump 10 frames"),
                ("I", "Insert / remove keyframe"), ("Q", "Cycle tool"), ("Shift Tab", "Toggle snap"), ("Ctrl Z · Ctrl Shift Z", "Undo · redo"), ("Shift E", "Crease selected edges (edit)"), ("E · I · Ctrl B · Ctrl R", "Extrude · inset · bevel · loop cut (edit)"), ("Shift (while dragging)", "Fine control: G / R / S, inset, bevel, slide, loop cut, sliders and number fields move a tenth as fast"), ("Shift D", "Duplicate the object (or the picked points / faces in Edit Mode) and move it"), ("M · Shift M", "Merge menu (center, cursor, collapse, first, last) · merge by distance (edit)"), ("F", "Fill a face from 3+ picked points or a loop of edges, or join two points (edit)"), ("Alt click · Shift Alt click", "Select the edge loop (smart through poles) · add it (edit)"), ("Ctrl click · Ctrl Shift click", "Shortest path from the last picked element · take it out (edit)"), ("Ctrl drag", "Take items out of the selection (edit)"), ("Shift L · Ctrl L", "Select edge loop · select linked (edit)"), ("Ctrl C · Ctrl V · Ctrl Shift V", "Copy · paste a detail · clipboard (edit)"), ("Ctrl Shift C · Ctrl Shift R", "Select copies of a piece · replace them (edit)"),
                ("Ctrl S / O / N", "Save / open / new (Ctrl Shift S: save as)"), ("F12", "Render image"), ("F9", "Live benchmark: speed at 10k - 5M polygons"), ("Ctrl Alt + / - / 0", "UI larger / smaller / default"), ("Ctrl PgUp / PgDn", "Switch workspace"), ("F1 · ?", "This window"),
                ("MMB", "Orbit (Shift pan, Ctrl zoom)"), ("Wheel", "Zoom (Ctrl/Shift pan, Alt scrub)"),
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
        if self.menu.is_none() && !self.help && self.drag.is_none() && self.modal.is_none() {
            if let Some((_, t)) = d.tips.iter().rev().find(|(r, _)| inr(*r, self.mouse)) {
                let t = t.clone();
                let tw = t.len() as f32 * 6.0 + 14.0;
                let r = [(self.mouse[0] + 10.0).min(w - tw - 4.0), (self.mouse[1] + 18.0).min(h - 26.0), tw, 18.0];
                d.rect(r, 4.0, c(0x111111));
                d.frame(r, 4.0, 1.0, c(0x3d3d3d));
                d.text(r[0] + tw / 2.0, r[1] + 9.0, &t, 10.0, c(0xe4e4e4), 1);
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
        0 => vec![("New / Reset Scene", "Ctrl N", Cmd::New), ("Save", "Ctrl S", Cmd::Save), ("Save As...", "Ctrl Shift S", Cmd::SaveAs), ("Open...", "Ctrl O", Cmd::Open), ("Import OBJ / JSON...", "", Cmd::ImportObj), ("Edit Imported Model", "", Cmd::EditImported), ("Clear Imported", "", Cmd::ClearImport), ("Quit", "", Cmd::Quit)],
        1 => vec![("Undo", "Ctrl Z", Cmd::Undo), ("Redo", "Ctrl Shift Z", Cmd::Redo), ("Copy Detail", "Ctrl C", Cmd::CopyDetail), ("Paste Detail", "Ctrl V", Cmd::PasteDetail), ("Clipboard", "Ctrl Shift V", Cmd::Clipboard), ("Select Copies", "Ctrl Shift C", Cmd::SelectCopies), ("Replace Copies", "Ctrl Shift R", Cmd::ReplaceCopies), ("Hide Selected", "H", Cmd::HideSel), ("Hide Unselected", "Shift H", Cmd::HideUns), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Deselect All", "Alt A", Cmd::Deselect), ("Select Edge Loop", "Shift L", Cmd::SelLoop), ("Select Linked", "Ctrl L", Cmd::SelLinked), ("Crease +0.1", "Ctrl E", Cmd::CreaseUp), ("Crease -0.1", "Ctrl Shift E", Cmd::CreaseDown), ("Select Edge Ring", "Ctrl Shift L", Cmd::SelRing), ("Select Face Loop", "", Cmd::SelFaceLoop), ("Merge", "M", Cmd::MergeMenu), ("Merge by Distance", "Shift M", Cmd::MergeDist), ("Select More", "Ctrl +", Cmd::SelMore), ("Select Less", "Ctrl -", Cmd::SelLess), ("Restore Deleted", "", Cmd::Restore), ("Extrude", "E", Cmd::Extrude), ("Duplicate", "Shift D", Cmd::Duplicate), ("Fill", "F", Cmd::Fill), ("Make Round", "", Cmd::MakeRound), ("Inset Faces", "I", Cmd::Inset), ("Bevel Edges", "Ctrl B", Cmd::Bevel), ("Loop Cut", "Ctrl R", Cmd::LoopCut), ("Edge Slide", "T", Cmd::EdgeSlide), ("Vertex Slide", "Shift V", Cmd::VertexSlide)],
        2 => vec![("Render Image", "F12", Cmd::Render), ("Jump to Start", "", Cmd::Start), ("Jump to End", "", Cmd::End), ("Play / Pause", "Space", Cmd::Play)],
        3 => vec![("UI Larger", "Ctrl Alt +", Cmd::UiUp), ("UI Smaller", "Ctrl Alt -", Cmd::UiDown), ("UI Default Size", "Ctrl Alt 0", Cmd::UiReset), ("Live Benchmark", "F9", Cmd::LiveBench)],
        4 => vec![("Keyboard Shortcuts", "F1", Cmd::Help)],
        10 => vec![("Object Mode", "Tab", Cmd::ModeObject), ("Edit Mode", "Tab", Cmd::ModeEdit), ("Sculpt Mode", "", Cmd::ModeSculpt)],
        11 => vec![("Solid / Wireframe", "Shift Z", Cmd::Wire), ("X-Ray", "Alt Z", Cmd::Xray), ("Overlays", "", Cmd::Overlays), ("Gizmo", "", Cmd::Gizmo), ("Patch Surface", "Shift P", Cmd::PatchSurface), ("Frame Selected", ". / Mouse 4", Cmd::Frame), ("Reset View", "Home", Cmd::ResetView)],
        12 => vec![("Camera", "", Cmd::SelObj(SLOT_CAMERA)), ("Sphere", "", Cmd::SelObj(SLOT_CUBE)), ("Light", "", Cmd::SelObj(SLOT_LIGHT)), ("Next", "Tab", Cmd::SelNext), ("None", "Alt A", Cmd::Deselect)],
        13 => vec![("Camera", "", Cmd::AddObj(SLOT_CAMERA)), ("Sphere", "", Cmd::AddObj(SLOT_CUBE)), ("Light", "", Cmd::AddObj(SLOT_LIGHT))],
        _ => vec![("Hide", "H", Cmd::HideSel), ("Unhide All", "Alt H", Cmd::UnhideAll), ("Delete", "X", Cmd::Del), ("Clear Location", "Alt G", Cmd::ClearLoc), ("Clear Rotation", "Alt R", Cmd::ClearRot), ("Clear Scale", "Alt S", Cmd::ClearScl), ("Snap On / Off", "Shift Tab", Cmd::Snap)],
    }
}
