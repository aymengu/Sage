//! Properties > Modifiers tab: the panel only (UI state, no modifier changes the mesh yet).

use crate::prelude::*;

const ROW_H: f32 = 20.0;
const UV_SMOOTH: [&str; 6] = ["None", "Keep Corners", "Keep Corners, Junctions", "Keep Corners, Junctions, Concave", "Keep Boundaries", "All"];
const BOUNDARY: [&str; 2] = ["All", "Keep Corners"];

/// One row of the modifier stack. Only Multiresolution exists for now, so its settings live here.
#[derive(Clone)]
pub(crate) struct Modifier {
    pub(crate) name: String,
    /// The screen icon: shown in the viewport.
    pub(crate) show: bool,
    /// Preview / Sculpt / Render levels and Quality (Blender's Multires numbers).
    pub(crate) levels: [u8; 3],
    pub(crate) quality: u8,
    pub(crate) optimal: bool,
    pub(crate) uv: usize,
    pub(crate) boundary: usize,
    pub(crate) creases: bool,
    pub(crate) normals: bool,
}

impl Modifier {
    fn multires(name: String) -> Self {
        Modifier { name, show: true, levels: [0; 3], quality: 4, optimal: true, uv: 4, boundary: 0, creases: true, normals: false }
    }
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

impl Blender {
    fn m_btn(&self, d: &mut Dl, r: R4, label: &str, act: Option<Act>) {
        d.rect(r, 3.0, if act.is_some() && self.hov(r) { c(0x4a4a4a) } else { c(0x3a3a3a) });
        d.text(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, label, 9.5, if act.is_some() { c(0xe0e0e0) } else { c(0xb0b0b0) }, 1);
        if let Some(a) = act {
            d.hit(r, a);
        }
    }

    /// Checkbox with its label to the right; dim and dead when `act` is None.
    fn m_check(&self, d: &mut Dl, x: f32, w: f32, y: f32, label: &str, on: bool, act: Option<Act>) {
        let bx = [x, y + 3.0, 10.0, 10.0];
        let live = act.is_some();
        d.rect(bx, 2.0, if on { Hsla { a: if live { 1.0 } else { 0.4 }, ..c(0x3d6fe0) } } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(x + 16.0, y + 8.0, label, 9.5, if live { c(0xcfcfcf) } else { c(0x6a6a6a) }, 0);
        if let Some(a) = act {
            d.hit([x, y, w, 16.0], a);
        }
    }

    /// A number field: left half steps down, right half steps up.
    fn m_num(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, v: u8, f: u8) {
        let r = [x, *y, w, 16.0];
        d.rect(r, 3.0, if self.hov(r) { c(0x353535) } else { c(0x2b2b2b) });
        d.tri([x + 7.0, *y + 8.0], 2.6, -1.0, c(0x8a8a8a));
        d.tri([x + w - 7.0, *y + 8.0], 2.6, 1.0, c(0x8a8a8a));
        d.text(x + 16.0, *y + 8.0, name, 9.5, c(0xd0d0d0), 0);
        d.text(x + w - 16.0, *y + 8.0, &v.to_string(), 9.5, c(0xffffff), 2);
        d.hit([x, *y, w / 2.0, 16.0], Act::ModStep(f, -1));
        d.hit([x + w / 2.0, *y, w / 2.0, 16.0], Act::ModStep(f, 1));
        *y += 20.0;
    }

    fn m_drop(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, title: &str, value: &str, f: u8) {
        d.text(x, *y + 6.0, title, 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let r = [x, *y, w, 17.0];
        d.rect(r, 3.0, if self.hov(r) { c(0x4a4a4a) } else { c(0x3a3a3a) });
        d.text(x + 7.0, *y + 8.5, &short(value, ((w - 24.0) / 5.0) as usize), 9.5, c(0xe0e0e0), 0);
        d.lines(&[[x + w - 14.0, *y + 7.0, x + w - 11.0, *y + 10.0], [x + w - 11.0, *y + 10.0, x + w - 8.0, *y + 7.0]], 1.2, c(0xcfcfcf));
        d.hit(r, Act::ModCycle(f));
        *y += 22.0;
    }

    fn m_icon(d: &mut Dl, kind: u8, m: [f32; 2], col: Hsla) {
        match kind {
            // multiresolution: a square cut into four
            0 => {
                d.frame([m[0] - 4.5, m[1] - 4.5, 9.0, 9.0], 1.0, 1.1, col);
                d.lines(&[[m[0], m[1] - 4.5, m[0], m[1] + 4.5], [m[0] - 4.5, m[1], m[0] + 4.5, m[1]]], 0.9, col);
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
            let pr = [x, add_y + 20.0, w, 46.0];
            d.rect(pr, 3.0, c(0x1b1b1b));
            d.frame(pr, 3.0, 1.0, c(0x3a3a3a));
            d.text(x + 8.0, pr[1] + 9.0, "Generate", 9.0, c(0x8a8a8a), 0);
            let ir = [x + 4.0, pr[1] + 18.0, w - 8.0, 20.0];
            d.rect(ir, 2.0, if self.hov(ir) { c(0x3d6fe0) } else { none() });
            Self::m_icon(d, 0, [ir[0] + 10.0, ir[1] + 10.0], c(0xd8d8d8));
            d.text(ir[0] + 24.0, ir[1] + 10.0, "Multiresolution", 10.0, c(0xf0f0f0), 0);
            d.hit(ir, Act::ModAdd);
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
            Self::m_icon(d, 0, [x + 13.0, *y + ROW_H / 2.0], c(0xe0e0e0));
            d.text(x + 26.0, *y + ROW_H / 2.0, &self.mods[i].name, 9.5, c(0xf0f0f0), 0);
            d.hit(rr, Act::ModSel(i));
            let show = self.mods[i].show;
            self.m_ibtn(d, [x + w - 58.0, *y + 2.0, 17.0, 16.0], 1, Some(show), Act::ModVis(i), if show { "Display modifier in viewport" } else { "Modifier hidden in viewport" });
            self.m_ibtn(d, [x + w - 40.0, *y + 2.0, 17.0, 16.0], 2, None, Act::ModDup(i), "Duplicate modifier");
            self.m_ibtn(d, [x + w - 22.0, *y + 2.0, 17.0, 16.0], 3, None, Act::ModDel(i), "Remove modifier");
            *y += ROW_H;
        }
        *y += 11.0;

        // Settings of the selected modifier (Multiresolution).
        let i = self.mod_sel.min(n - 1);
        let m = self.mods[i].clone();
        Self::m_icon(d, 0, [x + 7.0, *y + 8.0], c(0xd8d8d8));
        let nr = [x + 20.0, *y, w - 20.0 - 24.0, 17.0];
        d.rect(nr, 3.0, c(0x2b2b2b));
        d.text(nr[0] + 6.0, *y + 8.5, &m.name, 9.5, c(0xf0f0f0), 0);
        self.m_ibtn(d, [x + w - 21.0, *y, 21.0, 17.0], 1, Some(m.show), Act::ModVis(i), "Display modifier in viewport");
        *y += 23.0;
        // Apply / duplicate / remove strip.
        let sw = (w - 6.0) / 3.0;
        for (k, (kind, tip)) in [(4u8, "Apply modifier"), (2, "Duplicate modifier"), (3, "Remove modifier")].into_iter().enumerate() {
            let br = [x + k as f32 * (sw + 3.0), *y, sw, 18.0];
            d.rect(br, 3.0, if self.hov(br) { c(0x4a4a4a) } else { c(0x3a3a3a) });
            if kind == 4 {
                d.lines(&[[br[0] + sw / 2.0 - 4.0, br[1] + 9.0, br[0] + sw / 2.0 - 1.5, br[1] + 12.0], [br[0] + sw / 2.0 - 1.5, br[1] + 12.0, br[0] + sw / 2.0 + 4.5, br[1] + 5.0]], 1.5, c(0xe0e0e0));
            } else {
                Self::m_icon(d, kind, [br[0] + sw / 2.0, br[1] + 9.0], c(0xe0e0e0));
                d.hit(br, if kind == 2 { Act::ModDup(i) } else { Act::ModDel(i) });
            }
            d.tip(br, tip);
        }
        *y += 26.0;

        let lw = (w - 6.0) / 2.0;
        let rx = x + lw + 6.0;
        let (mut ly, mut ry) = (*y, *y);
        for (f, name) in ["Preview", "Sculpt", "Render"].iter().enumerate() {
            self.m_num(d, x, lw, &mut ly, name, m.levels[f], f as u8);
        }
        self.m_num(d, x, lw, &mut ly, "Quality", m.quality, 3);
        self.m_check(d, x, lw, ly, "Sculpt Base Mesh", false, None);
        ly += 20.0;
        self.m_check(d, x, lw, ly, "Optimal Display", m.optimal, Some(Act::ModFlag(0)));
        ly += 22.0;
        self.m_drop(d, x, lw, &mut ly, "UV Smooth:", UV_SMOOTH[m.uv], 0);
        self.m_drop(d, x, lw, &mut ly, "Boundary Smooth:", BOUNDARY[m.boundary], 1);
        self.m_check(d, x, lw, ly, "Use Creases", m.creases, Some(Act::ModFlag(1)));
        ly += 20.0;
        self.m_check(d, x, lw, ly, "Use Custom Normals", m.normals, Some(Act::ModFlag(2)));
        ly += 20.0;

        // Right column: the Multires buttons (they do nothing yet).
        let bw = w - lw - 6.0;
        for label in ["Subdivide", "Subdivide Simple", "Subdivide Linear", "Delete Higher", "Unsubdivide", "Reshape", "Apply Base", "", "Rebuild Subdivisions", "", "Save External..."].iter() {
            if !label.is_empty() {
                self.m_btn(d, [rx, ry, bw, 17.0], label, None);
            }
            ry += if label.is_empty() { 6.0 } else { 20.0 };
        }
        *y = ly.max(ry) + 4.0;
    }

    /// Add a Multiresolution modifier on top of the stack's end, selected.
    pub(crate) fn mod_add(&mut self) {
        let name = self.mod_name("Multiresolution");
        self.mods.push(Modifier::multires(name));
        self.mod_sel = self.mods.len() - 1;
        self.sv("mod_add", 0.0);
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
        }
    }

    pub(crate) fn mod_del(&mut self, i: usize) {
        if i < self.mods.len() {
            self.mods.remove(i);
            self.mod_sel = self.mod_sel.min(self.mods.len().saturating_sub(1));
        }
    }

    pub(crate) fn mod_step(&mut self, f: u8, dir: i8) {
        if let Some(m) = self.mods.get_mut(self.mod_sel) {
            let (lo, hi) = if f == 3 { (1i16, 10i16) } else { (0, 6) };
            let slot = if f == 3 { &mut m.quality } else { &mut m.levels[f as usize] };
            *slot = (*slot as i16 + dir as i16).clamp(lo, hi) as u8;
        }
    }

    pub(crate) fn mod_flag(&mut self, f: u8) {
        if let Some(m) = self.mods.get_mut(self.mod_sel) {
            let b = match f { 0 => &mut m.optimal, 1 => &mut m.creases, _ => &mut m.normals };
            *b = !*b;
        }
    }

    pub(crate) fn mod_cycle(&mut self, f: u8) {
        if let Some(m) = self.mods.get_mut(self.mod_sel) {
            if f == 0 {
                m.uv = (m.uv + 1) % UV_SMOOTH.len();
            } else {
                m.boundary = (m.boundary + 1) % BOUNDARY.len();
            }
        }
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
        }
    }
}
