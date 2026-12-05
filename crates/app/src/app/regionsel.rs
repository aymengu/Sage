//! Select Box / Select Circle / Select Lasso, in Object Mode and in Edit Mode (README, "Selection tools").
//!
//! The shapes and their tests are `forge_geometry::Region`; this file decides what the shapes are applied to
//! (objects, or the edit mesh's points / edges / faces through `region_select_edit` in `tools.rs`), how a
//! result joins the old selection (Set / Extend / Subtract), and draws the shape while it is being made.

use crate::prelude::*;
use forge_geometry::Region;

/// How a new selection joins the old one. The mode buttons set it; Shift = Extend and Ctrl = Subtract win over it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SelOp {
    Set,
    Extend,
    Subtract,
    Intersect,
}

impl Blender {
    /// Select Circle radius in UI units.
    pub(crate) fn circle_radius(&self) -> f32 {
        self.gv("circle_r", CIRCLE_R.2).clamp(CIRCLE_R.0, CIRCLE_R.1)
    }

    /// Wheel while a Select Circle drag is down: bigger / smaller by a tenth per notch.
    pub(crate) fn circle_wheel(&mut self, bigger: bool) {
        let r = self.circle_radius();
        let next = if bigger { (r * 1.1).max(r + 1.0) } else { (r / 1.1).min(r - 1.0) };
        self.sv("circle_r", next.clamp(CIRCLE_R.0, CIRCLE_R.1).round());
    }

    /// How the result of a drag joins the selection: Ctrl takes out, Shift adds, otherwise the mode the tool is
    /// set to.
    pub(crate) fn region_op(&self, shift: bool, ctrl: bool) -> SelOp {
        if ctrl {
            SelOp::Subtract
        } else if shift {
            SelOp::Extend
        } else if matches!(self.tool, 9..=11) {
            self.sel_op
        } else {
            SelOp::Set
        }
    }

    /// Blender's selection colours: the ACTIVE object is light orange, the other selected ones a darker orange (outline and origin).
    pub(crate) fn sel_color(&self, i: usize) -> u32 {
        if self.sel == Some(i) { 0xffaa40 } else { 0xed5700 }
    }

    /// Is object slot `i` selected (the active one, or one of the others)?
    pub(crate) fn is_sel(&self, i: usize) -> bool {
        self.sel == Some(i) || (self.sel_more.contains(&i) && self.visible(i))
    }

    /// Every selected object, the active one first.
    pub(crate) fn sel_slots(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.sel.into_iter().collect();
        v.extend(self.sel_more.iter().copied().filter(|i| Some(*i) != self.sel && self.visible(*i)));
        v
    }

    // ── mouse ──
    /// Left press in the viewport with Select Box / Circle / Lasso.
    pub(crate) fn region_down(&mut self, area: R4, p: [f32; 2], shift: bool, ctrl: bool) {
        match self.tool {
            10 => {
                let op = self.region_op(shift, ctrl);
                self.circ_last = p;
                self.drag = Some(Drag::Circle(op == SelOp::Subtract));
                let r = self.circle_radius();
                self.select_region(area, &Region::Circle { c: p, r }, op);
            }
            11 => {
                self.lasso = vec![p];
                self.drag = Some(Drag::Lasso);
            }
            _ => self.drag = Some(Drag::Box(p, shift)),
        }
    }

    /// The mouse moved with Select Circle held: stamp the circle again once it has travelled a little
    /// (the first press already did Set / Extend / Subtract; the rest only add, or only take out).
    pub(crate) fn circle_drag(&mut self, area: R4, p: [f32; 2], subtract: bool) {
        if (p[0] - self.circ_last[0]).hypot(p[1] - self.circ_last[1]) < 3.0 {
            return;
        }
        self.circ_last = p;
        let r = self.circle_radius();
        self.select_region(area, &Region::Circle { c: p, r }, if subtract { SelOp::Subtract } else { SelOp::Extend });
    }

    /// The mouse moved with Select Lasso held: grow the outline.
    pub(crate) fn lasso_drag(&mut self, p: [f32; 2]) {
        if self.lasso.last().is_none_or(|l| (l[0] - p[0]).hypot(l[1] - p[1]) >= 2.0) {
            self.lasso.push(p);
        }
    }

    /// Release of Select Box / Lasso: a press with hardly any movement is a click, otherwise the shape selects.
    pub(crate) fn region_release(&mut self, area: R4, drag: Drag, start: [f32; 2], shift: bool, ctrl: bool) {
        let op = self.region_op(shift, ctrl);
        let moved = self.mv >= 4.0;
        // Ctrl click in Edit Mode is the shortest path (Ctrl drag still takes items out); Ctrl Shift click takes the path out.
        if ctrl && !moved && self.editing() && matches!(drag, Drag::Box(..) | Drag::Lasso) {
            return self.edit_path_click(area, start, shift);
        }
        match drag {
            Drag::Box(..) if moved => self.select_region(area, &Region::rect(start, self.mouse), op),
            Drag::Lasso => {
                let pts = std::mem::take(&mut self.lasso);
                if moved && pts.len() >= 3 {
                    self.select_region(area, &Region::Lasso(pts), op);
                } else {
                    self.select_click(area, start, op);
                }
            }
            _ => self.select_click(area, start, op),
        }
    }

    // ── applying ──
    /// A click: the nearest thing under `p`, joined to the selection by `op` (Extend toggles it, like Shift click).
    pub(crate) fn select_click(&mut self, area: R4, p: [f32; 2], op: SelOp) {
        if self.editing() {
            self.edit_click(area, p, op == SelOp::Extend, op == SelOp::Subtract);
            return;
        }
        let hit = self.pick(area, p);
        let mut cur: BTreeSet<usize> = self.sel_slots().into_iter().collect();
        let active = match (op, hit) {
            (SelOp::Set, h) => {
                cur.clear();
                cur.extend(h);
                h
            }
            (_, None) => self.sel,
            (SelOp::Extend, Some(i)) => {
                // Shift click: an unselected object joins and becomes active; the active one leaves; another selected one becomes active.
                if self.sel == Some(i) {
                    cur.remove(&i);
                    cur.iter().next().copied()
                } else {
                    cur.insert(i);
                    Some(i)
                }
            }
            (SelOp::Intersect, Some(i)) => {
                cur.retain(|k| *k == i);
                cur.iter().next().copied()
            }
            (SelOp::Subtract, Some(i)) => {
                cur.remove(&i);
                if self.sel == Some(i) { cur.iter().next().copied() } else { self.sel }
            }
        };
        self.set_objects(active, cur);
    }

    /// Select what the shape covers: the edit mesh's points / edges / faces in Edit Mode, otherwise objects.
    pub(crate) fn select_region(&mut self, area: R4, region: &Region, op: SelOp) {
        if self.editing() {
            self.region_select_edit(area, region, op);
        } else if !self.sculpt {
            let hits = self.objects_in_region(area, region);
            let mut cur: BTreeSet<usize> = self.sel_slots().into_iter().collect();
            match op {
                SelOp::Set => cur = hits,
                SelOp::Extend => cur.extend(hits),
                SelOp::Subtract => {
                    for h in &hits {
                        cur.remove(h);
                    }
                }
                SelOp::Intersect => cur = cur.intersection(&hits).copied().collect(),
            }
            let active = self.sel.filter(|s| cur.contains(s)).or_else(|| cur.iter().next().copied());
            self.set_objects(active, cur);
        }
    }

    /// Make `set` the selected objects with `active` the active one (the active mesh follows it, see `select_slot`).
    fn set_objects(&mut self, active: Option<usize>, set: BTreeSet<usize>) {
        self.select_slot(active);
        self.sel_more = set.into_iter().filter(|i| Some(*i) != active).collect();
        let n = self.sel_slots().len();
        self.say(match n {
            0 => "Nothing selected".to_string(),
            1 => format!("Selected {}", self.obj_name(active.unwrap_or(self.mesh_slot))),
            n => format!("Selected {n} objects (active: {})", active.map(|i| self.obj_name(i)).unwrap_or_default()),
        });
    }

    /// The visible objects the shape touches. A mesh counts when a face that can be seen (not hidden behind
    /// another object or its own far side; all of them in X-ray) overlaps the shape; the camera and the light
    /// count by their origin, as they are picked.
    fn objects_in_region(&self, area: R4, region: &Region) -> BTreeSet<usize> {
        let pr = self.proj(area);
        let occ = self.occluder_scene(&pr);
        let mut out = BTreeSet::new();
        for i in 0..self.nslots() {
            if !self.visible(i) {
                continue;
            }
            if self.is_mesh(i) {
                let hit = if i == self.mesh_slot {
                    let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
                    mesh_in_region(&pr, occ.as_deref(), region, &verts, &self.ed.mesh.faces)
                } else {
                    self.world_mesh(i).is_some_and(|wm| mesh_in_region(&pr, occ.as_deref(), region, &wm.verts, &wm.faces))
                };
                if hit {
                    out.insert(i);
                }
            } else if !self.view.cam && pr.pt(self.obj_wpos(i)).is_some_and(|s| region.contains(s)) {
                out.insert(i);
            }
        }
        out
    }

    // ── drawing ──
    /// The outline of a lasso being drawn, and the circle of Select Circle (always under the mouse while that tool is active).
    pub(crate) fn draw_region_overlay(&self, d: &mut Dl, area: R4) {
        let col = c(0xe8e8e8);
        if matches!(self.drag, Some(Drag::Lasso)) && self.lasso.len() >= 2 {
            let pts = &self.lasso;
            let segs: Vec<[f32; 4]> = pts.windows(2).map(|w| [w[0][0], w[0][1], w[1][0], w[1][1]]).collect();
            if pts.len() >= 3 {
                d.poly(pts, Hsla { a: 0.09, ..col });
            }
            d.lines(&segs, 1.0, col);
            // the closing side the selection will use, dashed like Blender's
            d.dashed(pts[pts.len() - 1], pts[0], 1.0, Hsla { a: 0.7, ..col }, 3.0);
        }
        if self.tool == 10 && !self.sculpt && self.modal.is_none() && self.menu.is_none() && !self.fly && inr(area, self.mouse) {
            let held = matches!(self.drag, Some(Drag::Circle(_)));
            let r = self.circle_radius();
            d.circle(self.mouse, r, Hsla { a: if held { 0.14 } else { 0.06 }, ..col });
            d.ring(self.mouse, r, 1.0, Hsla { a: if held { 1.0 } else { 0.8 }, ..col });
        }
    }
}

/// Does a face of this mesh that is seen overlap the shape?
fn mesh_in_region(pr: &Proj, occ: Option<&super::occlude::Occluder>, region: &Region, verts: &[V3], faces: &[Vec<usize>]) -> bool {
    for f in faces {
        if f.len() < 3 || f.iter().any(|k| *k >= verts.len()) {
            continue;
        }
        let q: Vec<V3> = f.iter().map(|k| pr.q(verts[*k])).collect();
        if !q.iter().all(|v| pr.ok(*v)) {
            continue;
        }
        let s: Vec<[f32; 2]> = q.iter().map(|v| pr.s(*v)).collect();
        if !region.hits_polygon(&s) {
            continue;
        }
        let world: Vec<V3> = f.iter().map(|k| verts[*k]).collect();
        if occ.is_none_or(|o| o.face_mostly_visible(pr, &world)) {
            return true;
        }
    }
    false
}

impl Blender {
    /// A in Object Mode: every visible object is selected (the active one stays active).
    pub(crate) fn select_all_objects(&mut self) {
        let all: BTreeSet<usize> = (0..self.nslots()).filter(|i| self.visible(*i)).collect();
        let active = self.sel.filter(|s| all.contains(s)).or_else(|| all.iter().next().copied());
        self.set_objects(active, all);
    }

    /// Use select tool `id` (9 Box, 10 Circle, 11 Lasso) and make it the one the toolbar button shows.
    pub(crate) fn pick_sel_tool(&mut self, id: usize) {
        if let Some((_, name)) = SEL_TOOLS.iter().find(|t| t.0 == id) {
            self.tool = id;
            self.sel_grp = id;
            self.say(*name);
        }
    }
}
