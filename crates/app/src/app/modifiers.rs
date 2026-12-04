//! Properties > Modifiers tab: the panel only (UI state, no modifier changes the mesh yet).

use crate::prelude::*;

/// The modifiers the Add Modifier list offers (Blender's panel order).
pub(crate) const MODIFIER_KINDS: [&str; 5] = ["Shrinkwrap", "Subdivision Surface", "Decimate", "Solidify", "Mirror"];

impl Blender {
    /// One small push button; returns nothing, the click runs `act`.
    fn m_btn(&self, d: &mut Dl, r: R4, label: &str, act: Act) {
        d.rect(r, 3.0, if self.hov(r) { c(0x4a4a4a) } else { c(0x3a3a3a) });
        d.text(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, label, 9.5, c(0xe0e0e0), 1);
        d.hit(r, act);
    }

    /// A checkbox that sits at `x` (not at the label column of `p_check`), greyed and dead when `on_ok` is false.
    fn m_check(&self, d: &mut Dl, x: f32, y: f32, label: &str, key: &'static str, def: bool, on_ok: bool) {
        let on = self.gv(key, if def { 1.0 } else { 0.0 }) > 0.5;
        let bx = [x, y + 3.0, 10.0, 10.0];
        let fade = if on_ok { 1.0 } else { 0.4 };
        d.rect(bx, 2.0, if on { Hsla { a: fade, ..c(0x3d6fe0) } } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(x + 16.0, y + 8.0, label, 9.5, if on_ok { c(0xcfcfcf) } else { c(0x6a6a6a) }, 0);
        if on_ok {
            d.hit([x, y, 70.0, 16.0], Act::Toggle(key));
        }
    }

    /// A full-width slider row with its name inside the bar (Blender's Merge Distance look); dead and dim when `on_ok` is false.
    #[allow(clippy::too_many_arguments)]
    fn m_field(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, def: f32, on_ok: bool) {
        let r = [x, *y, w, 16.0];
        let v = self.gv(key, def);
        d.rect(r, 3.0, if on_ok { c(0x3a3a3a) } else { c(0x2a2a2a) });
        let tc = if on_ok { c(0xe0e0e0) } else { c(0x6a6a6a) };
        d.text(x + 6.0, *y + 8.0, name, 9.5, tc, 0);
        d.text(x + w - 6.0, *y + 8.0, &format!("{:.3} m", v), 9.5, tc, 2);
        if on_ok {
            d.hit(r, Act::Slide(key, 0.0, 1.0, 3, x, w));
        }
        *y += 20.0;
    }

    /// Mirror settings: Axis / Bisect / Flip columns, Mirror Object, Options.
    fn mirror_settings(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32) {
        let col = w / 3.0;
        let heads = ["Axis:", "Bisect:", "Flip:"];
        for (i, h) in heads.iter().enumerate() {
            d.text(x + i as f32 * col, *y + 6.0, h, 9.5, c(0xd0d0d0), 0);
        }
        *y += 16.0;
        let ax = ["X", "Y", "Z"];
        let keys: [[&'static str; 3]; 3] = [["mir_x", "mir_y", "mir_z"], ["bis_x", "bis_y", "bis_z"], ["flip_x", "flip_y", "flip_z"]];
        for a in 0..3 {
            for k in 0..3 {
                // Flip only works on an axis that is bisected.
                let ok = k < 2 || self.gv(keys[1][a], 0.0) > 0.5;
                self.m_check(d, x + k as f32 * col, *y, ax[a], keys[k][a], a == 0 && k == 0, ok);
            }
            *y += 18.0;
        }
        *y += 4.0;
        d.text(x, *y + 6.0, "Mirror Object:", 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let r = [x, *y, w, 16.0];
        d.rect(r, 3.0, c(0x2b2b2b));
        d.text(x + 6.0, *y + 8.0, "Object", 9.5, c(0x6a6a6a), 0);
        *y += 24.0;
        d.text(x, *y + 6.0, "Options:", 9.5, c(0xd0d0d0), 0);
        *y += 16.0;
        self.m_check(d, x, *y, "Vertex Groups", "mir_vg", true, true);
        self.m_check(d, x + w / 2.0, *y, "Clipping", "mir_clip", false, true);
        *y += 18.0;
        self.m_check(d, x, *y, "Merge", "mir_merge", true, true);
        *y += 20.0;
        let merge = self.gv("mir_merge", 1.0) > 0.5;
        self.m_field(d, x, w, y, "Merge Distance", "mir_md", 0.001, merge);
        let bis = ["bis_x", "bis_y", "bis_z"].iter().any(|k| self.gv(k, 0.0) > 0.5);
        self.m_field(d, x, w, y, "Bisect Distance", "mir_bd", 0.001, bis);
    }

    /// The Modifiers tab body: Add Modifier, the stack, and the settings of the selected modifier.
    pub(crate) fn modifiers_tab(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32) {
        // Add Modifier drop-down (the list opens under the button, two per row).
        let open = self.gv("mod_add", 0.0) > 0.5;
        let r = [x, *y, w, 18.0];
        d.rect(r, 3.0, if self.hov(r) { c(0x4a4a4a) } else { c(0x3a3a3a) });
        d.text(x + 8.0, *y + 9.0, "Add Modifier", 10.0, c(0xe0e0e0), 0);
        d.tri([x + w - 12.0, *y + 9.0], 3.0, 0.0, c(0xcfcfcf));
        d.hit(r, Act::Toggle("mod_add"));
        *y += 22.0;
        if open {
            let bw = (w - 3.0) / 2.0;
            for (i, k) in MODIFIER_KINDS.iter().enumerate() {
                let br = [x + (i % 2) as f32 * (bw + 3.0), *y + (i / 2) as f32 * 20.0, bw, 18.0];
                self.m_btn(d, br, k, Act::ModAdd(k));
            }
            *y += ((MODIFIER_KINDS.len() + 1) / 2) as f32 * 20.0 + 2.0;
        }
        // The stack.
        if self.mods.is_empty() {
            d.text(x, *y + 10.0, "No modifiers", 10.0, c(0x777777), 0);
            return;
        }
        let rows = self.mods.len();
        let lh = 18.0;
        d.rect([x, *y, w, rows as f32 * lh + 6.0], 3.0, c(0x1f1f1f));
        *y += 3.0;
        for (i, m) in self.mods.iter().enumerate() {
            let rr = [x + 2.0, *y, w - 4.0, lh];
            let on = i == self.mod_sel;
            d.rect(rr, 2.0, if on { c(0x3d6fe0) } else if self.hov(rr) { c(0x2d2d2d) } else { none() });
            d.text(x + 10.0, *y + lh / 2.0, m, 9.5, c(0xf0f0f0), 0);
            d.text(x + w - 22.0, *y + lh / 2.0, "x", 9.5, c(0xcfcfcf), 1);
            d.hit(rr, Act::ModSel(i));
            d.hit([x + w - 30.0, *y, 26.0, lh], Act::ModDel(i));
            *y += lh;
        }
        *y += 11.0;
        // Settings of the selected modifier.
        let m = self.mods[self.mod_sel.min(rows - 1)];
        d.rect([x, *y, w, 20.0], 3.0, c(0x3a3a3a));
        d.text(x + 8.0, *y + 10.0, m, 10.0, c(0xf0f0f0), 0);
        *y += 28.0;
        if m == "Mirror" {
            self.mirror_settings(d, x, w, y);
        } else {
            d.text(x, *y + 8.0, "Settings not built yet", 9.5, c(0x777777), 0);
            *y += 18.0;
        }
    }

    /// Add / select / remove a modifier (UI state only; not part of the undo timeline).
    pub(crate) fn mod_add(&mut self, kind: &'static str) {
        self.mods.push(kind);
        self.mod_sel = self.mods.len() - 1;
        self.sv("mod_add", 0.0);
    }

    pub(crate) fn mod_del(&mut self, i: usize) {
        if i < self.mods.len() {
            self.mods.remove(i);
            self.mod_sel = self.mod_sel.min(self.mods.len().saturating_sub(1));
        }
    }
}
