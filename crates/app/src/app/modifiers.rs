//! Properties > Modifiers tab. Two kinds exist, Multiresolution and Subdivision Surface, and both are real for display. Their level shows the
//! exact smooth surface of the active mesh through the GPU patch surface (`gpu_view.rs`, `multires_level`), live, with
//! no Subdivide / Delete Higher step: level 0 is the plain cage. The stack itself is app state (not saved, not undoable).

use crate::prelude::*;

const ROW_H: f32 = 20.0;
/// Deepest Preview level the slider offers.
pub(crate) const MAX_LEVEL: u8 = 6;
/// The kinds Add Modifier offers: (default name, slider label, hint under the settings). Index = `Modifier.kind`.
const KINDS: [(&str, &str, &str); 2] = [
    ("Multiresolution", "Preview", "Exact surface, live: no Subdivide step."),
    ("Subdivision Surface", "Levels Viewport", "Smooth surface of the cage, live."),
];

/// One row of the modifier stack.
#[derive(Clone)]
pub(crate) struct Modifier {
    pub(crate) name: String,
    /// 0 = Multiresolution, 1 = Subdivision Surface (index into `KINDS`).
    pub(crate) kind: usize,
    /// The screen icon: shown in the viewport.
    pub(crate) show: bool,
    /// Preview level: 0 = the cage as it is, 1.. = the smooth surface, each level splits every patch twice as fine.
    pub(crate) preview: u8,
    /// Creases bend the surface (off: the surface ignores them).
    pub(crate) creases: bool,
}

impl Modifier {
    fn new(kind: usize, name: String) -> Self {
        Modifier { name, kind, show: true, preview: 0, creases: true }
    }
}

impl Blender {
    /// Checkbox with its label to the right.
    fn m_check(&self, d: &mut Dl, x: f32, w: f32, y: f32, label: &str, on: bool, act: Act) {
        let bx = [x, y + 3.0, 10.0, 10.0];
        d.rect(bx, 2.0, if on { c(0x3d6fe0) } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(x + 16.0, y + 8.0, label, 9.5, c(0xcfcfcf), 0);
        d.hit([x, y, w, 16.0], act);
    }

    /// A slider like the Select Circle radius: dark bar, blue fill, name left, value right. Drag it, release confirms, right-click cancels.
    #[allow(clippy::too_many_arguments)]
    fn m_slide(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, label: &str, v: u8, i: usize, tip: &str) {
        let sr = [x, *y, w, 16.0];
        d.rect(sr, 3.0, c(0x2b2b2b));
        d.rect([sr[0], sr[1], sr[2] * (v as f32 / MAX_LEVEL as f32).clamp(0.0, 1.0), 16.0], 3.0, c(0x3d6fe0));
        d.text(sr[0] + 6.0, *y + 8.0, label, 9.5, c(0xdddddd), 0);
        d.text(sr[0] + sr[2] - 6.0, *y + 8.0, &v.to_string(), 9.5, c(0xdddddd), 2);
        d.hit(sr, Act::ModSlide(i, sr[0], sr[2]));
        d.tip(sr, tip);
        *y += 22.0;
    }

    fn m_icon(d: &mut Dl, kind: u8, m: [f32; 2], col: Hsla) {
        match kind {
            // multiresolution: a square cut into four
            0 => {
                d.frame([m[0] - 4.5, m[1] - 4.5, 9.0, 9.0], 1.0, 1.1, col);
                d.lines(&[[m[0], m[1] - 4.5, m[0], m[1] + 4.5], [m[0] - 4.5, m[1], m[0] + 4.5, m[1]]], 0.9, col);
            }
            // subdivision surface: a rounded square with a ring inside
            4 => {
                d.frame([m[0] - 4.5, m[1] - 4.5, 9.0, 9.0], 3.0, 1.1, col);
                d.ring(m, 1.8, 1.0, col);
            }
            // screen
            1 => {
                d.frame([m[0] - 5.0, m[1] - 4.0, 10.0, 7.0], 1.0, 1.1, col);
                d.line([m[0] - 2.5, m[1] + 5.0], [m[0] + 2.5, m[1] + 5.0], 1.1, col);
            }
            // duplicate: two squares
            2 => {
                d.frame([m[0] - 4.5, m[1] - 4.5, 6.5, 6.5], 1.0, 1.0, col);
                d.frame([m[0] - 2.0, m[1] - 2.0, 6.5, 6.5], 1.0, 1.0, col);
            }
            // remove
            _ => d.lines(&[[m[0] - 3.5, m[1] - 3.5, m[0] + 3.5, m[1] + 3.5], [m[0] - 3.5, m[1] + 3.5, m[0] + 3.5, m[1] - 3.5]], 1.3, col),
        }
    }

    /// A small icon button; `on` paints it lit (blue) like a toggled screen icon.
    fn m_ibtn(&self, d: &mut Dl, r: R4, kind: u8, on: Option<bool>, act: Act, tip: &str) {
        let hov = self.hov(r);
        d.rect(r, 3.0, match on { Some(true) => c(0x3d6fe0), _ if hov => c(0x4a4a4a), _ => none() });
        let col = match on { Some(true) => c(0xffffff), Some(false) => c(0x7a7a7a), None => c(0xcfcfcf) };
        Self::m_icon(d, kind, [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], col);
        d.hit(r, act);
        d.tip(r, tip);
    }

    /// The Modifiers tab body: Add Modifier, the stack, and the settings of the selected modifier.
    pub(crate) fn modifiers_tab(&mut self, d: &mut Dl, x: f32, w: f32, y: &mut f32) {
        let add_y = *y;
        let open = self.gv("mod_add", 0.0) > 0.5;
        let r = [x, add_y, w, 18.0];
        d.rect(r, 3.0, if open { c(0x3d6fe0) } else if self.hov(r) { c(0x4a4a4a) } else { c(0x3a3a3a) });
        d.text(x + 8.0, add_y + 9.0, "Add Modifier", 10.0, c(0xf0f0f0), 0);
        d.lines(&[[x + w - 16.0, add_y + 7.0, x + w - 12.0, add_y + 11.0], [x + w - 12.0, add_y + 11.0, x + w - 8.0, add_y + 7.0]], 1.3, c(0xe0e0e0));
        d.hit(r, Act::Toggle("mod_add"));
        *y += 24.0;

        if self.mods.is_empty() {
            d.text(x, *y + 10.0, "No modifiers", 10.0, c(0x777777), 0);
        } else {
            self.stack_and_settings(d, x, w, y);
        }

        // The list drops over everything below the button.
        if open {
            let pr = [x, add_y + 20.0, w, 66.0];
            d.rect(pr, 3.0, c(0x1b1b1b));
            d.frame(pr, 3.0, 1.0, c(0x3a3a3a));
            d.text(x + 8.0, pr[1] + 9.0, "Generate", 9.0, c(0x8a8a8a), 0);
            let ir = [x + 4.0, pr[1] + 18.0, w - 8.0, 20.0];
            d.rect(ir, 2.0, if self.hov(ir) { c(0x3d6fe0) } else { none() });
            Self::m_icon(d, 0, [ir[0] + 10.0, ir[1] + 10.0], c(0xd8d8d8));
            d.text(ir[0] + 24.0, ir[1] + 10.0, KINDS[0].0, 10.0, c(0xf0f0f0), 0);
            d.hit(ir, Act::ModAdd(0));
            let ir2 = [ir[0], ir[1] + 20.0, ir[2], 20.0];
            d.rect(ir2, 2.0, if self.hov(ir2) { c(0x3d6fe0) } else { none() });
            Self::m_icon(d, 4, [ir2[0] + 10.0, ir2[1] + 10.0], c(0xd8d8d8));
            d.text(ir2[0] + 24.0, ir2[1] + 10.0, KINDS[1].0, 10.0, c(0xf0f0f0), 0);
            d.hit(ir2, Act::ModAdd(1));
        }
    }

    fn stack_and_settings(&mut self, d: &mut Dl, x: f32, w: f32, y: &mut f32) {
        let n = self.mods.len();
        d.rect([x, *y, w, n as f32 * ROW_H + 6.0], 3.0, c(0x1f1f1f));
        *y += 3.0;
        self.mod_list_y = *y;
        let dragging = matches!(self.drag, Some(Drag::ModRow(_)));
        for i in 0..n {
            let rr = [x + 2.0, *y, w - 4.0, ROW_H];
            let on = i == self.mod_sel;
            d.rect(rr, 2.0, if on { c(0x3d6fe0) } else if !dragging && self.hov(rr) { c(0x2d2d2d) } else { none() });
            Self::m_icon(d, if self.mods[i].kind == 1 { 4 } else { 0 }, [x + 13.0, *y + ROW_H / 2.0], c(0xe0e0e0));
            d.text(x + 26.0, *y + ROW_H / 2.0, &self.mods[i].name, 9.5, c(0xf0f0f0), 0);
            d.hit(rr, Act::ModSel(i));
            let show = self.mods[i].show;
            self.m_ibtn(d, [x + w - 58.0, *y + 2.0, 17.0, 16.0], 1, Some(show), Act::ModVis(i), if show { "Display modifier in viewport" } else { "Modifier hidden in viewport" });
            self.m_ibtn(d, [x + w - 40.0, *y + 2.0, 17.0, 16.0], 2, None, Act::ModDup(i), "Duplicate modifier");
            self.m_ibtn(d, [x + w - 22.0, *y + 2.0, 17.0, 16.0], 3, None, Act::ModDel(i), "Remove modifier");
            *y += ROW_H;
        }
        *y += 11.0;

        // Settings of the selected modifier: just what does something.
        let i = self.mod_sel.min(n - 1);
        let (name, kind, show, preview, creases) = {
            let m = &self.mods[i];
            (m.name.clone(), m.kind.min(KINDS.len() - 1), m.show, m.preview, m.creases)
        };
        Self::m_icon(d, if kind == 1 { 4 } else { 0 }, [x + 7.0, *y + 8.0], c(0xd8d8d8));
        let nr = [x + 20.0, *y, w - 20.0 - 24.0, 17.0];
        d.rect(nr, 3.0, c(0x2b2b2b));
        d.text(nr[0] + 6.0, *y + 8.5, &name, 9.5, c(0xf0f0f0), 0);
        self.m_ibtn(d, [x + w - 21.0, *y, 21.0, 17.0], 1, Some(show), Act::ModVis(i), "Display modifier in viewport");
        *y += 26.0;
        self.m_slide(d, x, w, y, KINDS[kind].1, preview, i, "Detail of the smooth surface in the viewport, 0 = the cage. Drag; right-click cancels");
        self.m_check(d, x, w, *y, "Use Creases", creases, Act::ModCrease(i));
        *y += 22.0;
        d.text(x, *y + 6.0, KINDS[kind].2, 9.0, c(0x777777), 0);
        *y += 16.0;
    }

    /// Add a modifier of `kind` at the end of the stack, selected.
    pub(crate) fn mod_add(&mut self, kind: usize) {
        let kind = kind.min(KINDS.len() - 1);
        let name = self.mod_name(KINDS[kind].0);
        self.mods.push(Modifier::new(kind, name));
        self.mod_sel = self.mods.len() - 1;
        self.sv("mod_add", 0.0);
        self.multires_changed();
    }

    /// `base`, or `base.001`, `base.002`... the first not used yet.
    fn mod_name(&self, base: &str) -> String {
        let root = match base.rsplit_once('.') {
            Some((r, n)) if n.len() == 3 && n.chars().all(|ch| ch.is_ascii_digit()) => r,
            _ => base,
        };
        if !self.mods.iter().any(|m| m.name == root) {
            return root.to_string();
        }
        (1..).map(|k| format!("{root}.{k:03}")).find(|nm| !self.mods.iter().any(|m| &m.name == nm)).unwrap()
    }

    pub(crate) fn mod_dup(&mut self, i: usize) {
        if let Some(m) = self.mods.get(i).cloned() {
            let name = self.mod_name(&m.name);
            self.mods.insert(i + 1, Modifier { name, ..m });
            self.mod_sel = i + 1;
            self.multires_changed();
        }
    }

    pub(crate) fn mod_del(&mut self, i: usize) {
        if i < self.mods.len() {
            self.mods.remove(i);
            self.mod_sel = self.mod_sel.min(self.mods.len().saturating_sub(1));
            self.multires_changed();
        }
    }

    pub(crate) fn mod_vis(&mut self, i: usize) {
        if let Some(m) = self.mods.get_mut(i) {
            m.show = !m.show;
            self.multires_changed();
        }
    }

    pub(crate) fn mod_crease(&mut self, i: usize) {
        if let Some(m) = self.mods.get_mut(i) {
            m.creases = !m.creases;
            self.multires_changed();
        }
    }

    /// Set Preview of row `i` (also the cancel path of a slider drag).
    pub(crate) fn mod_set_level(&mut self, i: usize, v: u8) {
        if let Some(m) = self.mods.get_mut(i) {
            let v = v.min(MAX_LEVEL);
            if m.preview != v {
                m.preview = v;
                self.multires_changed();
            }
        }
    }

    /// The slider's bar runs from `x` over `w`; the level is where the mouse is along it.
    pub(crate) fn mod_slide_to(&mut self, i: usize, x: f32, w: f32, px: f32) {
        let f = ((px - x) / w.max(1.0)).clamp(0.0, 1.0);
        self.mod_set_level(i, (f * MAX_LEVEL as f32).round() as u8);
    }

    /// Dragging a row: it follows the mouse up and down the list, the others move out of the way.
    pub(crate) fn mod_drag(&mut self, i: usize, y: f32) {
        let n = self.mods.len();
        if n < 2 || i >= n {
            return;
        }
        let t = (((y - self.mod_list_y) / ROW_H).floor() as i64).clamp(0, n as i64 - 1) as usize;
        if t != i {
            let m = self.mods.remove(i);
            self.mods.insert(t, m);
            self.mod_sel = t;
            self.drag = Some(Drag::ModRow(t));
            self.multires_changed();
        }
    }

    /// The Preview level the viewport shows: the deepest of the modifiers that are shown (levels do not stack), `None` when
    /// every Multiresolution is hidden or at 0.
    pub(crate) fn multires_level(&self) -> Option<u32> {
        self.mods.iter().filter(|m| m.show && m.preview > 0).map(|m| m.preview as u32).max()
    }

    /// Whether the surface bends at creases: off only when the deepest shown modifier says so.
    pub(crate) fn multires_creases(&self) -> bool {
        self.mods.iter().filter(|m| m.show && m.preview > 0).max_by_key(|m| m.preview).is_none_or(|m| m.creases)
    }
}
