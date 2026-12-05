//! Properties > Modifiers tab. Two kinds exist, Multiresolution and Subdivision Surface, and both are real for display. Their level shows the
//! exact smooth surface of the active mesh through the GPU patch surface (`gpu_view.rs`, `multires_level`), live: level 0 is the plain cage.
//! **Multiresolution works like ZBrush's:** an **SDiv** slider over the levels made so far, **Divide** (one more level, up to
//! `drawable_sdiv` (what the renderer really draws: SDiv 24, the shaders' limit, through the node queue; only what the camera sees is built), **Del Higher**, **Del Lower** (the current level
//! becomes the cage) and **Apply** (the current level becomes the mesh, the modifier goes). No creases. Del Lower and Apply build the
//! polygons on the CPU, so they refuse above `BAKE_MAX_FACES`. The stack itself is app state (not saved, not undoable).
//! **Join (first small step):** the ACTIVE mesh is the base; the other meshes listed under Targets are joined into it with the
//! seam welded within a distance (`forge_geometry::join`). The result is worked out live from where the objects are NOW (the
//! readout changes when a target moves) and **Apply** makes it the active mesh and deletes the targets. It is not drawn in the
//! viewport yet and has no bevel / blend (README Handoff, What next 6b). Its **Union / Difference** modes cut the meshes where
//! they cross (`forge_geometry::boolean`) instead of welding.

use crate::prelude::*;
use sage_patch::short_count;

const ROW_H: f32 = 20.0;
/// Deepest Preview level the slider offers.
pub(crate) const MAX_LEVEL: u8 = 6;
/// Join: the Weld slider runs 0..=`WELD_MAX` steps of `WELD_UNIT` (world units, 0.2 at the far end).
const WELD_MAX: u8 = 40;
const WELD_UNIT: f32 = 0.005;
/// Join: the live readout is worked out only up to this many faces (Apply has its own limit, `BAKE_MAX_FACES`).
const JOIN_LIVE_FACES: usize = 50_000;
/// Union / Difference: the Bevel Width slider runs 0..=`BEVEL_MAX` steps of `BEVEL_UNIT` world units (0 = no bevel, 0.5 at the far end).
const BEVEL_MAX: u8 = 50;
const BEVEL_UNIT: f32 = 0.01;
/// Bevel rows along the seam: 1..=`BEVEL_SEGS_MAX`.
const BEVEL_SEGS_MAX: u8 = 6;
/// Union / Difference: the live readout only up to this many faces in all (the cut is much more work than the weld).
const BOOL_LIVE_FACES: usize = 1_500;
/// Union / Difference: most (triangles of one mesh) x (triangles of the other) the cut will take on.
const BOOL_MAX_WORK: usize = 4_000_000;
/// Most faces Del Lower / Apply will build on the CPU.
const BAKE_MAX_FACES: usize = 250_000;
/// The kinds Add Modifier offers: (default name, slider label, hint under the settings). Index = `Modifier.kind`.
const KINDS: [(&str, &str, &str); 3] = [
    ("Multiresolution", "SDiv", "Exact surface, live. Divide adds a level; no creases."),
    ("Subdivision Surface", "Levels Viewport", "Smooth surface of the cage, live."),
    ("Join", "Weld", "Join shares seam points; Union / Difference cut the meshes where they cross."),
];

/// One row of the modifier stack.
#[derive(Clone)]
pub(crate) struct Modifier {
    pub(crate) name: String,
    /// 0 = Multiresolution, 1 = Subdivision Surface, 2 = Join (index into `KINDS`).
    pub(crate) kind: usize,
    /// The screen icon: shown in the viewport.
    pub(crate) show: bool,
    /// Shown level (SDiv): 0 = the cage as it is, 1.. = the smooth surface, each level splits every patch twice as fine.
    pub(crate) preview: u8,
    /// Multiresolution: levels made with Divide so far (the SDiv slider runs 0..=levels). Unused by Subdivision Surface.
    pub(crate) levels: u8,
    /// Creases bend the surface (off: the surface ignores them). Subdivision Surface only: a Multiresolution never uses them.
    pub(crate) creases: bool,
    /// Join only: the objects joined into the active mesh (document ids, so they survive renumbering).
    pub(crate) targets: Vec<ObjectId>,
    /// Join only: seam weld distance in `WELD_UNIT` steps (0 = just join, no sharing of points).
    pub(crate) weld: u8,
    /// Join only: 0 = join and weld, 1 = Union, 2 = Difference (the targets are carved out of the active mesh).
    pub(crate) mode: u8,
    /// Union / Difference: bevel width along the seam in `BEVEL_UNIT` steps (0 = none).
    pub(crate) bevel: u8,
    /// Union / Difference: rows of the seam bevel (more than one = a round profile).
    pub(crate) segs: u8,
}

impl Modifier {
    fn new(kind: usize, name: String) -> Self {
        Modifier { name, kind, show: true, preview: 0, levels: 0, creases: kind == 1, targets: vec![], weld: if kind == 2 { 4 } else { 0 }, mode: 0, bevel: 0, segs: 3 }
    }

    /// The deepest level the slider of this row reaches.
    fn max_level(&self) -> u8 {
        match self.kind {
            0 => self.levels,
            2 if self.mode != 0 => BEVEL_MAX,
            2 => WELD_MAX,
            _ => MAX_LEVEL,
        }
    }

    /// What the row's slider holds: the shown level, or for Join the weld steps.
    pub(crate) fn slider(&self) -> u8 {
        match (self.kind, self.mode) {
            (2, 0) => self.weld,
            (2, _) => self.bevel,
            _ => self.preview,
        }
    }

    fn set_slider(&mut self, v: u8) {
        if self.kind == 2 {
            if self.mode == 0 {
                self.weld = v;
            } else {
                self.bevel = v;
            }
        } else {
            self.preview = v;
        }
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
    fn m_slide(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, label: &str, v: u8, shown: &str, max: u8, i: usize, tip: &str) {
        let sr = [x, *y, w, 16.0];
        d.rect(sr, 3.0, c(0x2b2b2b));
        d.rect([sr[0], sr[1], sr[2] * (v as f32 / max.max(1) as f32).clamp(0.0, 1.0), 16.0], 3.0, c(0x3d6fe0));
        d.text(sr[0] + 6.0, *y + 8.0, label, 9.5, c(0xdddddd), 0);
        d.text(sr[0] + sr[2] - 6.0, *y + 8.0, shown, 9.5, c(0xdddddd), 2);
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
            // join: two squares sharing a seam
            5 => {
                d.frame([m[0] - 5.0, m[1] - 3.5, 5.5, 7.0], 1.0, 1.1, col);
                d.frame([m[0] - 0.5, m[1] - 3.5, 5.5, 7.0], 1.0, 1.1, col);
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

    /// The icon of a stack row of `kind`.
    fn row_icon(kind: usize) -> u8 {
        match kind {
            1 => 4,
            2 => 5,
            _ => 0,
        }
    }

    /// A text button like ZBrush's: dark, lit on hover; greyed and without a hit area when `enabled` is off.
    fn m_btn(&self, d: &mut Dl, r: R4, label: &str, enabled: bool, act: Act, tip: &str) {
        d.rect(r, 3.0, if enabled && self.hov(r) { c(0x4a4a4a) } else { c(0x333333) });
        d.text(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, label, 10.0, if enabled { c(0xe8e8e8) } else { c(0x6a6a6a) }, 1);
        if enabled {
            d.hit(r, act);
        }
        d.tip(r, tip);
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

        // The list drops over everything below the button. It is drawn on the overlay layer: text labels are painted
        // above their layer's rectangles, so on the same layer "No modifiers" and the rows showed through it.
        if open {
            let prev_layer = d.li;
            d.li = 1;
            let pr = [x, add_y + 20.0, w, 86.0];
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
            let ir3 = [ir[0], ir2[1] + 20.0, ir[2], 20.0];
            d.rect(ir3, 2.0, if self.hov(ir3) { c(0x3d6fe0) } else { none() });
            Self::m_icon(d, 5, [ir3[0] + 10.0, ir3[1] + 10.0], c(0xd8d8d8));
            d.text(ir3[0] + 24.0, ir3[1] + 10.0, KINDS[2].0, 10.0, c(0xf0f0f0), 0);
            d.hit(ir3, Act::ModAdd(2));
            d.li = prev_layer;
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
            Self::m_icon(d, Self::row_icon(self.mods[i].kind), [x + 13.0, *y + ROW_H / 2.0], c(0xe0e0e0));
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
        let (name, kind, show, preview, levels, creases, slider) = {
            let m = &self.mods[i];
            (m.name.clone(), m.kind.min(KINDS.len() - 1), m.show, m.preview, m.levels, m.creases, m.slider())
        };
        Self::m_icon(d, Self::row_icon(kind), [x + 7.0, *y + 8.0], c(0xd8d8d8));
        let nr = [x + 20.0, *y, w - 20.0 - 24.0, 17.0];
        d.rect(nr, 3.0, c(0x2b2b2b));
        d.text(nr[0] + 6.0, *y + 8.5, &name, 9.5, c(0xf0f0f0), 0);
        self.m_ibtn(d, [x + w - 21.0, *y, 21.0, 17.0], 1, Some(show), Act::ModVis(i), "Display modifier in viewport");
        *y += 26.0;
        let max = self.mods[i].max_level();
        if kind == 2 && self.mods[i].mode != 0 {
            let shown = if slider == 0 { "off".to_string() } else { format!("{:.2}", slider as f32 * BEVEL_UNIT) };
            self.m_slide(d, x, w, y, "Bevel", slider, &shown, max, i, "Rounds the seam where the meshes meet, in world units (0 = off). Drag; right-click cancels");
        } else if kind == 2 {
            let shown = format!("{:.3}", slider as f32 * WELD_UNIT);
            self.m_slide(d, x, w, y, KINDS[kind].1, slider, &shown, max, i, "Points of a target closer than this to the base are shared. Drag; right-click cancels");
        } else {
            self.m_slide(d, x, w, y, KINDS[kind].1, preview, &preview.to_string(), max, i, "Level shown in the viewport, 0 = the cage. Drag; right-click cancels");
        }
        if kind == 0 {
            let drawable = sage_patch::multires::drawable_sdiv(&self.ed.mesh.faces).min(255) as u8;
            // ZBrush's block: Divide on the left, Del Higher over Del Lower on the right.
            let half = (w - 4.0) / 2.0;
            let top = *y;
            self.m_btn(d, [x, top, half, 40.0], "Divide", levels < drawable, Act::ModDivide(i), "Add one more level and show it (4 times the polygons)");
            self.m_btn(d, [x + half + 4.0, top, half, 18.0], "Del Higher", preview < levels, Act::ModDelHigher(i), "Delete the levels above the one shown");
            self.m_btn(d, [x + half + 4.0, top + 22.0, half, 18.0], "Del Lower", preview > 0, Act::ModDelLower(i), "Make the level shown the cage and delete the levels below it");
            *y += 46.0;
            self.m_btn(d, [x, *y, w, 18.0], "Apply", true, Act::ModApply(i), "Turn the level shown into the mesh and remove this modifier");
            *y += 24.0;
            let polys = sage_patch::multires::polygons_at(&self.ed.mesh.faces, preview as u32);
            d.text(x, *y + 6.0, &format!("Polygons: {}", short_count(polys)), 9.5, c(0xb0b0b0), 0);
            *y += 16.0;
        } else if kind == 2 {
            self.join_settings(d, x, w, y, i);
        } else {
            self.m_check(d, x, w, *y, "Use Creases", creases, Act::ModCrease(i));
            *y += 22.0;
        }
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
            let v = v.min(m.max_level());
            if m.slider() != v {
                m.set_slider(v);
                // A Join weld has nothing to redraw in the viewport yet.
                if m.kind != 2 {
                    self.multires_changed();
                }
            }
        }
    }

    /// The slider's bar runs from `x` over `w`; the level is where the mouse is along it.
    pub(crate) fn mod_slide_to(&mut self, i: usize, x: f32, w: f32, px: f32) {
        let f = ((px - x) / w.max(1.0)).clamp(0.0, 1.0);
        let max = self.mods.get(i).map_or(0, |m| m.max_level());
        self.mod_set_level(i, (f * max as f32).round() as u8);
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

    /// Divide: one more level on top of the ones made, shown at once.
    pub(crate) fn mod_divide(&mut self, i: usize) {
        let drawable = sage_patch::multires::drawable_sdiv(&self.ed.mesh.faces).min(255) as u8;
        let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 0) else { return };
        if m.levels >= drawable {
            return self.say(format!("SDiv {drawable} is the deepest level this surface draws"));
        }
        m.levels += 1;
        m.preview = m.levels;
        let n = m.levels;
        self.mod_sel = i;
        self.multires_changed();
        let polys = sage_patch::multires::polygons_at(&self.ed.mesh.faces, n as u32);
        self.say(format!("SDiv {n}: {} polygons", short_count(polys)));
    }

    /// Del Higher: the levels above the one shown go.
    pub(crate) fn mod_del_higher(&mut self, i: usize) {
        if let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 0 && m.preview < m.levels) {
            m.levels = m.preview;
            self.multires_changed();
            self.say("Deleted the higher levels");
        }
    }

    /// Builds the active mesh's cage subdivided `level` times and puts it in as the mesh (one undo step), or says why not.
    fn bake_active(&mut self, level: u8, label: &str) -> bool {
        if self.modal.is_some() {
            self.say(format!("{label}: finish the running tool first"));
            return false;
        }
        let m = self.edit_mesh();
        match sage_patch::multires::bake(&m.pos, &m.faces, level as u32, BAKE_MAX_FACES) {
            Err(e) => {
                self.say(format!("{label}: {e}"));
                false
            }
            Ok((mut pos, faces)) => {
                // Refuse rather than bake a smooth mesh and drop the sculpt.
                if let Err(e) = self.bake_sculpt(&m, level as u32, &mut pos) {
                    self.say(format!("{label}: {e}"));
                    return false;
                }
                self.ed.checkpoint();
                self.put_edit_mesh(EditMesh::new(pos, faces), &[], &BTreeSet::new());
                self.commit_edit(label, None);
                true
            }
        }
    }

    /// Del Lower: the level shown becomes the cage, the levels below it are gone; what is above stays on top of it.
    pub(crate) fn mod_del_lower(&mut self, i: usize) {
        let Some(m) = self.mods.get(i).filter(|m| m.kind == 0 && m.preview > 0) else { return };
        let k = m.preview;
        if self.bake_active(k, "Del Lower") {
            if let Some(m) = self.mods.get_mut(i) {
                m.levels -= k;
                m.preview = 0;
            }
            self.multires_changed();
            self.say("Del Lower: the level shown is the cage now");
        }
    }

    /// Apply: the level shown becomes the mesh and the modifier is removed (at level 0 it is just removed).
    pub(crate) fn mod_apply(&mut self, i: usize) {
        if self.mods.get(i).is_some_and(|m| m.kind == 2) {
            return self.join_apply(i);
        }
        let Some(m) = self.mods.get(i).filter(|m| m.kind == 0) else { return };
        let k = m.preview;
        if k > 0 && !self.bake_active(k, "Apply Multiresolution") {
            return;
        }
        self.mods.remove(i);
        self.mod_sel = self.mod_sel.min(self.mods.len().saturating_sub(1));
        self.multires_changed();
        if k > 0 {
            self.say(format!("Applied SDiv {k}"));
        }
    }

    /// The Preview level the viewport shows: the deepest of the modifiers that are shown (levels do not stack), `None` when
    /// every Multiresolution is hidden or at 0.
    pub(crate) fn multires_level(&self) -> Option<u32> {
        self.mods.iter().filter(|m| m.kind < 2 && m.show && m.preview > 0).map(|m| m.preview as u32).max()
    }

    /// Whether the surface bends at creases: off only when the deepest shown modifier says so.
    pub(crate) fn multires_creases(&self) -> bool {
        self.mods.iter().filter(|m| m.kind < 2 && m.show && m.preview > 0).max_by_key(|m| m.preview).is_none_or(|m| m.kind == 1 && m.creases)
    }
}

impl Blender {
    /// Join settings: the target list, Add Selected, the live readout and Apply.
    fn join_settings(&mut self, d: &mut Dl, x: f32, w: f32, y: &mut f32, i: usize) {
        let targets = self.mods[i].targets.clone();
        let mode = self.mods[i].mode;
        let bw = (w - 8.0) / 3.0;
        for (k, (label, tip)) in [("Join", "Join the meshes and share seam points (Weld)"), ("Union", "Cut where they cross, keep the outside of both"), ("Difference", "Carve the targets out of the active mesh")].into_iter().enumerate() {
            let r = [x + k as f32 * (bw + 4.0), *y, bw, 18.0];
            d.rect(r, 3.0, if mode == k as u8 { c(0x3d6fe0) } else if self.hov(r) { c(0x4a4a4a) } else { c(0x333333) });
            d.text(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, label, 10.0, c(0xe8e8e8), 1);
            d.hit(r, Act::ModJoinMode(i, k as u8));
            d.tip(r, tip);
        }
        *y += 24.0;
        if mode != 0 && self.mods[i].bevel > 0 {
            // Segments: one button per row count; the round profile starts at two rows.
            let segs = self.mods[i].segs;
            d.text(x, *y + 9.0, "Segments", 9.5, c(0xb0b0b0), 0);
            let n = BEVEL_SEGS_MAX as usize;
            let (x0, sw) = (x + 56.0, (w - 56.0 - (n as f32 - 1.0) * 2.0) / n as f32);
            for k in 1..=n {
                let r = [x0 + (k - 1) as f32 * (sw + 2.0), *y, sw, 18.0];
                d.rect(r, 3.0, if segs as usize == k { c(0x3d6fe0) } else if self.hov(r) { c(0x4a4a4a) } else { c(0x333333) });
                d.text(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, &k.to_string(), 10.0, c(0xe8e8e8), 1);
                d.hit(r, Act::ModBevelSegs(i, k as u8));
                d.tip(r, "Rows of the bevel along the seam (2 or more: round)");
            }
            *y += 24.0;
        }
        d.text(x, *y + 6.0, "Targets", 9.5, c(0xb0b0b0), 0);
        *y += 16.0;
        if targets.is_empty() {
            d.text(x, *y + 6.0, "None yet", 9.5, c(0x777777), 0);
            *y += 16.0;
        }
        for (k, id) in targets.iter().enumerate() {
            let name = self.objs.iter().position(|o| o == id).filter(|s| self.is_mesh(*s)).map(|s| self.obj_name(s));
            let r = [x, *y, w, 18.0];
            d.rect(r, 2.0, c(0x262626));
            d.text(x + 6.0, *y + 9.0, name.as_deref().unwrap_or("(missing)"), 9.5, if name.is_some() { c(0xe0e0e0) } else { c(0x9a6a6a) }, 0);
            self.m_ibtn(d, [x + w - 20.0, *y + 1.0, 17.0, 16.0], 3, None, Act::ModTargetDel(i, k), "Remove from the targets");
            *y += 20.0;
        }
        *y += 2.0;
        self.m_btn(d, [x, *y, w, 18.0], "Add Selected", true, Act::ModTargetAdd(i), "Add the other selected meshes (Shift+click them); the active mesh is the base");
        *y += 24.0;
        if !targets.is_empty() {
            let present: usize = targets.iter().filter_map(|id| self.objs.iter().position(|o| o == id)).filter(|s| *s != self.mesh_slot && self.is_mesh(*s)).map(|s| self.world_face_count(s)).sum();
            let live_max = if mode == 0 { JOIN_LIVE_FACES } else { BOOL_LIVE_FACES };
            let line = if self.ed.mesh.faces.len() + present > live_max {
                "Too big for the live readout (Apply still works)".to_string()
            } else {
                match self.join_eval(i) {
                    Ok(j) if mode == 0 => format!("{} points, {} faces, {} welded", short_count(j.pos.len() as f64), short_count(j.faces.len() as f64), j.welded),
                    Ok(j) if j.note.is_empty() => format!("{} points, {} faces", short_count(j.pos.len() as f64), short_count(j.faces.len() as f64)),
                    Ok(j) => format!("{} points, {} faces, {}", short_count(j.pos.len() as f64), short_count(j.faces.len() as f64), j.note),
                    Err(e) => e,
                }
            };
            d.text(x, *y + 6.0, &line, 9.5, c(0xb0b0b0), 0);
            *y += 16.0;
            self.m_btn(d, [x, *y, w, 18.0], "Apply", true, Act::ModApply(i), "Join the targets into the active mesh and delete them");
            *y += 24.0;
        }
    }

    /// Mesh slots (other than the active one) that Join row `i` lists as targets.
    pub(crate) fn join_slots(&self, i: usize) -> Vec<usize> {
        let Some(m) = self.mods.get(i).filter(|m| m.kind == 2) else { return vec![] };
        m.targets.iter().filter_map(|id| self.objs.iter().position(|o| o == id)).filter(|s| *s != self.mesh_slot && self.is_mesh(*s)).collect()
    }

    /// The Join row whose result the viewport draws instead of the base and its targets: the first shown one with a live target,
    /// outside Edit Mode and only while the result is small enough to work out live (the same limits as the readout).
    pub(crate) fn join_view(&self) -> Option<usize> {
        if self.editing() || !self.visible(self.mesh_slot) || !self.is_mesh(self.mesh_slot) {
            return None;
        }
        let i = self.mods.iter().position(|m| m.kind == 2 && m.show && !m.targets.is_empty())?;
        let slots = self.join_slots(i);
        if slots.is_empty() {
            return None;
        }
        let live_max = if self.mods[i].mode == 0 { JOIN_LIVE_FACES } else { BOOL_LIVE_FACES };
        let present: usize = slots.iter().map(|s| self.world_face_count(*s)).sum();
        (self.ed.mesh.faces.len() + present <= live_max).then_some(i)
    }

    /// Add every other selected mesh to the targets of Join row `i`.
    pub(crate) fn mod_target_add(&mut self, i: usize) {
        let base = self.mesh_slot;
        let ids: Vec<ObjectId> = self.sel_slots().into_iter().filter(|s| *s != base && self.is_mesh(*s)).map(|s| self.objs[s]).collect();
        let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 2) else { return };
        let fresh: Vec<ObjectId> = ids.into_iter().filter(|id| !m.targets.contains(id)).collect();
        if fresh.is_empty() {
            return self.say("Select other mesh objects first (Shift+click); the active mesh is the base");
        }
        let n = fresh.len();
        m.targets.extend(fresh);
        self.say(format!("Join: {n} target(s) added"));
    }

    pub(crate) fn mod_join_mode(&mut self, i: usize, k: u8) {
        if let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 2) {
            m.mode = k.min(2);
        }
    }

    pub(crate) fn mod_bevel_segs(&mut self, i: usize, k: u8) {
        if let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 2) {
            m.segs = k.clamp(1, BEVEL_SEGS_MAX);
        }
    }

    pub(crate) fn mod_target_del(&mut self, i: usize, k: usize) {
        if let Some(m) = self.mods.get_mut(i).filter(|m| m.kind == 2 && k < m.targets.len()) {
            m.targets.remove(k);
        }
    }

    /// The active mesh with the targets of Join row `i` joined into it, worked out from where everything is now. Points are in
    /// the active mesh's own space; targets are carried over through the world. Creases and loose edges follow.
    pub(crate) fn join_eval(&self, i: usize) -> Result<forge_geometry::Joined, String> {
        use forge_geometry::glam::Mat3;
        let m = self.mods.get(i).filter(|m| m.kind == 2).ok_or("not a Join modifier")?;
        if !self.is_mesh(self.mesh_slot) {
            return Err("no active mesh".into());
        }
        // World -> the active mesh's space: the map is affine, so the origin and the three unit points fix it.
        let o = self.cube_t([0.0; 3]);
        let col = |a: V3| {
            let p = self.cube_t(a);
            Vec3::new(p[0] - o[0], p[1] - o[1], p[2] - o[2])
        };
        let lin = Mat3::from_cols(col([1.0, 0.0, 0.0]), col([0.0, 1.0, 0.0]), col([0.0, 0.0, 1.0]));
        if lin.determinant().abs() < 1e-9 {
            return Err("the active mesh has zero scale".into());
        }
        let inv = lin.inverse();
        let o = Vec3::from(o);
        let to_local = |w: V3| (inv * (Vec3::from(w) - o)).to_array();
        // The weld is set in world units; the join works in the base's space.
        let mean_scale = (lin.x_axis.length() + lin.y_axis.length() + lin.z_axis.length()) / 3.0;
        let weld = m.weld as f32 * WELD_UNIT / mean_scale.max(1e-6);
        let bevel_w = m.bevel as f32 * BEVEL_UNIT / mean_scale.max(1e-6);

        struct Owned {
            pos: Vec<V3>,
            faces: Vec<Vec<usize>>,
            creases: BTreeMap<(usize, usize), f32>,
            loose: BTreeSet<(usize, usize)>,
        }
        let doc = self.proj.doc();
        let mut owned: Vec<Owned> = vec![];
        for id in &m.targets {
            let Some(s) = self.objs.iter().position(|o| o == id) else { continue };
            if s == self.mesh_slot || !self.is_mesh(s) {
                continue;
            }
            let Some(wm) = self.world_mesh(s) else { continue };
            let creases = match doc.object(*id).map(|o| &o.kind) {
                Some(ObjectKind::Mesh(mid)) => doc
                    .mesh(*mid)
                    .map(|mesh| mesh.creases().iter().map(|((a, b), w)| ((*a as usize, *b as usize), *w)).collect())
                    .unwrap_or_default(),
                _ => BTreeMap::new(),
            };
            owned.push(Owned {
                pos: wm.verts.iter().map(|p| to_local(*p)).collect(),
                faces: (*wm.faces).clone(),
                creases,
                loose: wm.loose.iter().copied().collect(),
            });
        }
        let base = &self.ed.mesh;
        let mut parts = vec![forge_geometry::JoinPart { pos: &base.pos, faces: &base.faces, creases: &base.creases, loose: &base.loose }];
        parts.extend(owned.iter().map(|o| forge_geometry::JoinPart { pos: &o.pos, faces: &o.faces, creases: &o.creases, loose: &o.loose }));
        if m.mode == 0 {
            return Ok(forge_geometry::join(&parts, weld));
        }
        // Union / Difference: one target after the other, each cut against what is there so far. Creases and loose edges are not carried.
        let op = if m.mode == 1 { forge_geometry::BoolOp::Union } else { forge_geometry::BoolOp::Difference };
        let (mut pos, mut faces) = (base.pos.clone(), base.faces.clone());
        let mut note = String::new();
        for o in &owned {
            let (p, f, seam) = forge_geometry::boolean_seam(&pos, &faces, &o.pos, &o.faces, op, BOOL_MAX_WORK)?;
            (pos, faces) = (p, f);
            // The seam bevel: a failed bevel leaves the cut as it is and says why (shown in the readout).
            if bevel_w > 0.0 && !seam.is_empty() {
                match forge_geometry::bevel_edges(&pos, &faces, &seam, bevel_w, m.segs.clamp(1, BEVEL_SEGS_MAX) as usize, m.segs > 1) {
                    Ok((p, f)) => (pos, faces) = (p, f),
                    Err(e) => note = format!("no bevel: {e}"),
                }
            }
        }
        Ok(forge_geometry::Joined { pos, faces, note, ..Default::default() })
    }

    /// Apply of a Join row: the joined mesh becomes the active mesh (one undo step), the targets are deleted (one undo step
    /// each, as Delete does), the modifier goes.
    fn join_apply(&mut self, i: usize) {
        if self.modal.is_some() {
            return self.say("Apply Join: finish the running tool first");
        }
        let Some(m) = self.mods.get(i) else { return };
        let mut slots: Vec<usize> = m.targets.iter().filter_map(|id| self.objs.iter().position(|o| o == id)).filter(|s| *s != self.mesh_slot && self.is_mesh(*s)).collect();
        if slots.is_empty() {
            return self.say("Apply Join: no targets");
        }
        slots.sort_unstable_by(|a, b| b.cmp(a));
        slots.dedup();
        let total: usize = self.ed.mesh.faces.len() + slots.iter().map(|s| self.world_face_count(*s)).sum::<usize>();
        if total > BAKE_MAX_FACES {
            return self.say(format!("Apply Join: {} faces is more than {} (the CPU limit)", short_count(total as f64), short_count(BAKE_MAX_FACES as f64)));
        }
        let j = match self.join_eval(i) {
            Ok(j) => j,
            Err(e) => return self.say(format!("Apply Join: {e}")),
        };
        let base = self.mesh_slot;
        let n = slots.len();
        self.ed.checkpoint();
        self.put_edit_mesh(EditMesh { pos: j.pos, faces: j.faces, creases: j.creases, loose: j.loose }, &[], &BTreeSet::new());
        self.commit_edit("Apply Join", None);
        for s in slots {
            self.delete_slot(s);
        }
        self.select_slot(Some(base));
        let mode = self.mods.get(i).map_or(0, |m| m.mode);
        self.mods.remove(i);
        self.mod_sel = self.mod_sel.min(self.mods.len().saturating_sub(1));
        self.multires_changed();
        let tail = if j.note.is_empty() { String::new() } else { format!(" ({})", j.note) };
        self.say(match mode {
            0 => format!("Joined {n} object(s), {} points welded", j.welded),
            1 => format!("Union of {n} object(s){tail}"),
            _ => format!("Carved {n} object(s) out{tail}"),
        });
    }
}
