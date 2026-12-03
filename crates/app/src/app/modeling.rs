//! Edit-mode modeling tools: extrude (E), inset (I), bevel (Ctrl B) and loop cut (Ctrl R).
//!
//! The topology work lives in `forge_geometry::EditMesh`. Inset, bevel and loop cut run as a modal:
//! every mouse move rebuilds the result from the mesh as it was when the tool started, so the amount
//! can go up and down freely, and Esc simply puts that mesh back.
//!
//! **Loop cut works like Blender's Ctrl R.** Nothing needs to be selected: the edge nearest the cursor
//! (visible, next to a quad) is cut in the middle across its whole ring and the new loop is shown as the
//! selection (phase 0, the mesh under the cursor changes as the mouse moves); the wheel / Up / Down change
//! the number of cuts; the first click fixes the edge and starts the slide (phase 1: the loop follows the
//! mouse along the edge, measured from where the click was); the second click confirms; right-click or Esc
//! in the slide keeps the loop in the middle (phase 2), right-click or Esc before it cancels.

use crate::prelude::*;
use forge_geometry::{EditMesh, Picked};

/// What a running inset / bevel / loop-cut modal needs to rebuild its result.
#[derive(Clone)]
pub(crate) struct EditPre {
    pub(crate) mesh: EditMesh,
    pub(crate) sel: Selection,
    /// Select mode when the tool started (a loop cut in face mode drops to edge mode; Esc goes back).
    pub(crate) sel_mode: SelectMode,
    /// 'i' inset, 'b' bevel, 'l' loop cut, 'e' edge slide.
    pub(crate) kind: char,
    /// Loop cut: number of cuts.
    pub(crate) n: usize,
    /// Bevel: the length that a full mouse sweep stands for (the shortest selected edge).
    pub(crate) unit: f32,
    /// The line shown in the viewport while the tool runs.
    pub(crate) status: String,
    /// Loop cut: the edge being cut (the ring runs through it; the cut is measured from its first end).
    pub(crate) edge: Option<(usize, usize)>,
    /// Loop cut phase: 0 hovering (the edge follows the mouse), 1 sliding, 2 finished centred.
    pub(crate) phase: u8,
}

impl Blender {
    pub(crate) fn edit_mesh(&self) -> EditMesh {
        EditMesh { pos: self.ed.mesh.pos.clone(), faces: self.ed.mesh.faces.clone(), creases: self.ed.mesh.creases.clone() }
    }

    /// Takes an operation's result. `sel` are the vertices it wants selected; `faces` are faces that kept
    /// their place (extrude, inset), which in edge and face mode say more precisely what stays selected.
    fn put_edit_mesh(&mut self, m: EditMesh, sel: &[usize], faces: &BTreeSet<usize>) {
        let mut evs = vec![false; m.pos.len()];
        for v in sel {
            if let Some(e) = evs.get_mut(*v) {
                *e = true;
            }
        }
        self.ed.select = if self.ed.mode != SelectMode::Vertex && !faces.is_empty() {
            Selection::from_faces(&m, faces)
        } else {
            Selection::from_verts(&m, evs)
        };
        // Face mode cannot show a bare loop or edge (loop cut): drop to edge mode so the selection stays visible.
        if self.ed.mode == SelectMode::Face && self.ed.select.faces.is_empty() && !sel.is_empty() {
            self.ed.mode = SelectMode::Edge;
        }
        self.ed.mesh.pos = m.pos;
        self.ed.mesh.faces = m.faces;
        self.ed.mesh.creases = m.creases;
    }

    /// E: pulls the selected faces (or open-boundary edges) out as new geometry and starts a move,
    /// along the face normal when it lines up with an axis. Extrude and move are ONE undo step,
    /// committed when the move is confirmed; Esc takes the extrusion back too.
    pub(crate) fn extrude_sel(&mut self) {
        if !self.edit {
            return self.say("Extrude works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        let faces = self.ed.select.faces_in(&m);
        let mut n = [0.0_f32; 3];
        for f in &faces {
            let p: Vec<V3> = m.faces[*f].iter().map(|v| m.pos[*v]).collect();
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                n = add(n, [(a[1] - b[1]) * (a[2] + b[2]), (a[2] - b[2]) * (a[0] + b[0]), (a[0] - b[0]) * (a[1] + b[1])]);
            }
        }
        let kept = faces.iter().copied().collect();
        match m.extrude(&self.ed.select) {
            Err(e) => self.say(e),
            Ok(new) => {
                self.ed.checkpoint();
                let back = Box::new((self.ed.mesh.clone(), self.ed.select.clone(), self.ed.mode));
                self.put_edit_mesh(m, &new, &kept);
                self.modal_begin('g');
                if self.modal.is_none() {
                    // No move could start (nothing left selected): the extrusion alone is the step.
                    return self.commit_edit("Extrude", None);
                }
                let wn = rotv(n, self.cube_rot());
                let l = dot(wn, wn).sqrt();
                if let Some(mo) = self.modal.as_mut() {
                    mo.back = Some(back);
                    if l > 1e-9 {
                        if let Some(a) = (0..3).find(|a| (wn[*a] / l).abs() > 0.9) {
                            mo.ax = a as i32;
                        }
                    }
                }
                self.modal_update();
            }
        }
    }

    /// Ctrl X in Edit Mode: dissolve the selected edges (merge the faces on both sides), or in vertex mode the selected two-edge vertices. One undo step.
    pub(crate) fn dissolve_selected(&mut self) {
        if !self.edit {
            return self.say("Dissolve works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        // Vertex mode dissolves the two-edge vertices (what dissolving a loop leaves behind), edge mode the edges,
        // face mode merges the picked faces (only the edges between two picked faces go).
        let res = match self.ed.mode {
            SelectMode::Vertex => m.dissolve_vertices(&self.ed.select.verts),
            SelectMode::Edge => m.dissolve_edges(&self.ed.select),
            SelectMode::Face => m.dissolve_faces(&self.ed.select.faces),
        };
        match res {
            Err(e) => self.say(e),
            Ok(new) => {
                self.ed.checkpoint();
                self.put_edit_mesh(m, &new, &BTreeSet::new());
                self.commit_edit("Dissolve", None);
                self.say("Dissolved the selection");
            }
        }
    }

    /// M in Edit Mode: merge the selected vertices into one at their average (Merge at Center). One undo step.
    pub(crate) fn merge_selected(&mut self) {
        if !self.edit {
            return self.say("Merge works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        match m.merge_vertices(&self.ed.select.verts) {
            Err(e) => self.say(e),
            Ok(new) => {
                self.ed.checkpoint();
                self.ed.mode = SelectMode::Vertex;
                self.put_edit_mesh(m, &new, &BTreeSet::new());
                self.commit_edit("Merge", None);
                self.say("Merged at center");
            }
        }
    }

    /// Shift M / Edit menu: merge the selected vertices that lie within `MERGE_DISTANCE` of each other
    /// (Blender's Merge by Distance, default 0.0001) as one undo step; says how many went away.
    pub(crate) fn merge_by_distance_selected(&mut self) {
        const MERGE_DISTANCE: f32 = 0.0001;
        if !self.edit {
            return self.say("Merge by Distance works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        match m.merge_by_distance(&self.ed.select.verts, MERGE_DISTANCE) {
            Err(e) => self.say(e),
            Ok((0, _)) => self.say("Merge by Distance: no vertices within reach"),
            Ok((n, new)) => {
                self.ed.checkpoint();
                self.ed.mode = SelectMode::Vertex;
                self.put_edit_mesh(m, &new, &BTreeSet::new());
                self.commit_edit("Merge by Distance", None);
                self.say(&format!("Removed {n} vertices"));
            }
        }
    }

    /// I (inset), Ctrl B (bevel) and Ctrl R (loop cut) in Edit Mode.
    pub(crate) fn edit_op_start(&mut self, kind: char) {
        if !self.edit {
            return self.say("Modeling tools work in Edit Mode");
        }
        if kind == 'l' && self.vp.is_none() {
            return self.say("Loop Cut needs the 3D viewport");
        }
        let mesh = self.edit_mesh();
        let sel = self.ed.select.clone();
        let edges = sel.edges_in(&mesh);
        let unit = edges
            .iter()
            .map(|(a, b)| {
                let d = sub(mesh.pos[*a], mesh.pos[*b]);
                dot(d, d).sqrt()
            })
            .fold(f32::MAX, f32::min);
        let unit = if unit.is_finite() && unit < f32::MAX { unit } else { 1.0 };
        let mut probe = mesh.clone();
        let tried = match kind {
            'i' => probe.inset(&sel, 0.3),
            'b' => probe.bevel(&sel, 0.1 * unit),
            'e' => probe.edge_slide(&edges, 0.1).map(|_| vec![]),
            'v' if !self.ed.select.verts.iter().any(|x| *x) => Err("Vertex Slide: select a vertex first".to_string()),
            'v' => Ok(vec![]),
            _ => Ok(vec![]), // loop cut: the edge under the cursor is picked while the tool runs
        };
        if let Err(e) = tried {
            return self.say(e);
        }
        self.ed.checkpoint();
        let chosen: Vec<usize> = (0..self.ed.mesh.pos.len()).filter(|k| self.ed.select.verts[*k]).collect();
        self.modal = Some(Modal {
            obj: false,
            mode: kind,
            ax: -1,
            start: self.mouse,
            i: 1,
            pos: self.obj_pos(self.mesh_slot),
            rot: self.cube_rot(),
            scl: self.cube_scl(),
            cv: self.ed.mesh.pos.clone(),
            sel: chosen,
            pre: Some(Box::new(EditPre { mesh, sel, sel_mode: self.ed.mode, kind, n: 1, unit, status: String::new(), edge: None, phase: 0 })),
            back: None,
        });
        self.edit_op_update();
    }

    /// Rebuilds the tool's result from the mesh it started with, for the current mouse position.
    pub(crate) fn edit_op_update(&mut self) {
        let Some(m) = self.modal.clone() else { return };
        let Some(pre) = m.pre.as_ref() else { return };
        let dx = self.mouse[0] - m.start[0];
        let mut work = pre.mesh.clone();
        let mut new_edge = None;
        let (res, status) = match pre.kind {
            'i' => {
                let t = (dx / 300.0).clamp(0.0, 0.95);
                (work.inset(&pre.sel, t), format!("Inset    Thickness {:.0}%", t * 100.0))
            }
            'b' => {
                let w = (dx.abs() / 250.0 + 0.02) * pre.unit;
                let st = if pre.n > 1 { format!("Bevel    Width {w:.3}    {} segments    (wheel / Up / Down to change)", pre.n) } else { format!("Bevel    Width {w:.3}    (wheel / Up / Down: segments)") };
                (work.bevel_with(&pre.sel, w, pre.n, true), st)
            }
            'e' => {
                // The chain follows the mouse: the sign is chosen so moving toward a side on screen slides that way.
                let edges = pre.sel.edges_in(&pre.mesh);
                let t = self.edge_slide_factor(&pre.mesh, &edges, m.start).clamp(-0.99, 0.99);
                let r = work.edge_slide(&edges, t);
                (r, format!("Edge Slide    {:+.0}%    (move the mouse: along the edge follows it, up / down / sideways also slide)", t * 100.0))
            }
            'v' => {
                // Each picked vertex slides along the edge that points most the way the mouse moved.
                let verts: Vec<usize> = (0..pre.mesh.pos.len()).filter(|k| pre.sel.verts[*k]).collect();
                let moves = self.vertex_slide_moves(&pre.mesh, &verts, m.start);
                let r = if moves.is_empty() { Err(String::new()) } else { work.vertex_slide(&moves).map(|_| vec![]) };
                (r, "Vertex Slide    (move the mouse along the edge you want)".to_string())
            }
            _ => {
                // Loop cut: hovering picks the edge, sliding measures the mouse along it from the click.
                let hover = if pre.phase == 0 { self.pick_ring_edge(&pre.mesh, self.mouse) } else { pre.edge };
                new_edge = hover;
                let mut slide = 0.0_f32;
                if pre.phase == 1 {
                    if let Some(e) = hover {
                        if let (Some(p0), Some(p1)) = (self.edge_param(&pre.mesh, e, m.start), self.edge_param(&pre.mesh, e, self.mouse)) {
                            slide = (2.0 * (p1 - p0)).clamp(-0.98, 0.98);
                        }
                    }
                }
                let cuts = if pre.n == 1 { "1 cut".to_string() } else { format!("{} cuts", pre.n) };
                let st = match (pre.phase, hover) {
                    (_, None) => "Loop Cut    point at a face    (right-click / Esc: cancel)".to_string(),
                    (0, _) => format!("Loop Cut    {cuts}    (wheel / Up / Down: number of cuts, click: slide, right-click: cancel)"),
                    _ => format!("Loop Cut    {cuts}    Slide {:+.0}%    (click: confirm, right-click / Esc: keep centred)", slide * 100.0),
                };
                match hover {
                    Some((a, b)) => (work.loop_cut_ring(a, b, pre.n, slide), st),
                    None => (Err(String::new()), st),
                }
            }
        };
        // Inset keeps the picked faces in place; the other tools select what they created.
        let kept = if pre.kind == 'i' { pre.sel.faces.clone() } else { BTreeSet::new() };
        match res {
            // Edge slide moves vertices only: the selection stays exactly as it was.
            Ok(_) if pre.kind == 'e' || pre.kind == 'v' => self.ed.mesh.pos = work.pos,
            Ok(sel) => self.put_edit_mesh(work, &sel, &kept),
            Err(_) => {
                let (mesh, sel) = (pre.mesh.clone(), pre.sel.clone());
                self.ed.mesh.pos = mesh.pos;
                self.ed.mesh.faces = mesh.faces;
                self.ed.mesh.creases = mesh.creases;
                self.ed.select = sel;
            }
        }
        if let Some(p) = self.modal.as_mut().and_then(|m| m.pre.as_mut()) {
            p.status = status;
            if p.kind == 'l' && p.phase == 0 {
                p.edge = new_edge;
            }
        }
    }

    /// G G and T in Edit Mode: Vertex Slide in vertex select mode, Edge Slide otherwise.
    pub(crate) fn start_slide(&mut self) {
        let kind = if self.ed.mode == SelectMode::Vertex { 'v' } else { 'e' };
        self.edit_op_start(kind);
    }

    fn screen_of(&self, pr: &Proj, p: V3) -> Option<[f32; 2]> {
        let q = pr.q(self.cube_t(p));
        pr.ok(q).then(|| pr.s(q))
    }

    /// Edge Slide amount that makes the chain follow the mouse: a probe slide by 0.5 shows which way
    /// (and how far) the chain moves on screen, and the mouse movement since the start is measured
    /// along that. Falls back to 300 px = 100 % when the chain moves less than a few pixels on screen.
    fn edge_slide_factor(&self, mesh: &EditMesh, edges: &[(usize, usize)], start: [f32; 2]) -> f32 {
        let mv = [self.mouse[0] - start[0], self.mouse[1] - start[1]];
        let fallback = mv[0] / 300.0;
        let Some(area) = self.vp else { return fallback };
        let pr = self.proj(area);
        let mut probe = mesh.clone();
        let Ok(moved) = probe.edge_slide(edges, 0.5) else { return fallback };
        let (mut d, mut c) = ([0.0_f32; 2], 0.0_f32);
        for v in moved {
            if let (Some(a), Some(b)) = (self.screen_of(&pr, mesh.pos[v]), self.screen_of(&pr, probe.pos[v])) {
                d = [d[0] + b[0] - a[0], d[1] + b[1] - a[1]];
                c += 1.0;
            }
        }
        if c == 0.0 {
            return fallback;
        }
        let d = [d[0] / c, d[1] / c];
        let l2 = d[0] * d[0] + d[1] * d[1];
        if l2 < 4.0 {
            return fallback;
        }
        // Control direction: the chain's own screen direction, leaned toward the screen diagonal whose
        // signs match it (right and down count as "positive" on an axis the chain barely uses). Moving
        // exactly along the chain still makes it follow the cursor 1:1; moving up / down (or across)
        // also slides it, in a fixed, predictable sense, instead of doing nothing.
        let dl = l2.sqrt();
        let sign = |x: f32| if x.abs() > 0.3 * dl && x < 0.0 { -1.0_f32 } else { 1.0 };
        let (gx, gy) = (sign(d[0]) * 0.7071, sign(d[1]) * 0.7071);
        let cv = [d[0] / dl + 0.8 * gx, d[1] / dl + 0.8 * gy];
        let cl = (cv[0] * cv[0] + cv[1] * cv[1]).sqrt();
        let c = [cv[0] / cl, cv[1] / cl];
        // A chain that is short on screen would otherwise fly across with a tiny movement: at least 80 units of travel.
        let travel = (d[0] * c[0] + d[1] * c[1]).max(80.0);
        0.5 * (mv[0] * c[0] + mv[1] * c[1]) / travel
    }

    /// Vertex Slide: for every picked vertex the neighbour whose edge points most the way the mouse
    /// moved since `start`, and how far along that edge the mouse has gone (0 until it moves).
    fn vertex_slide_moves(&self, mesh: &EditMesh, verts: &[usize], start: [f32; 2]) -> Vec<(usize, usize, f32)> {
        let Some(area) = self.vp else { return vec![] };
        let pr = self.proj(area);
        let mv = [self.mouse[0] - start[0], self.mouse[1] - start[1]];
        let ml = (mv[0] * mv[0] + mv[1] * mv[1]).sqrt();
        let mut out = vec![];
        for &v in verts {
            let Some(sv) = self.screen_of(&pr, mesh.pos[v]) else { continue };
            let mut best: Option<(usize, f32, f32)> = None; // neighbour, alignment, amount
            for nb in mesh.neighbors(v) {
                let Some(sn) = self.screen_of(&pr, mesh.pos[nb]) else { continue };
                let e = [sn[0] - sv[0], sn[1] - sv[1]];
                let el = (e[0] * e[0] + e[1] * e[1]).sqrt();
                if el < 1.0 {
                    continue;
                }
                let along = mv[0] * e[0] + mv[1] * e[1];
                let align = if ml > 2.0 { along / (ml * el) } else { 0.0 };
                if best.is_none_or(|b| align > b.1) {
                    best = Some((nb, align, if ml > 2.0 { (along / (el * el.max(60.0))).clamp(0.0, 0.99) } else { 0.0 }));
                }
            }
            if let Some((nb, _, t)) = best {
                out.push((v, nb, t));
            }
        }
        out
    }

    /// Where `pt` falls along the edge `(a, b)` on screen, 0 at `a` and 1 at `b` (not clamped).
    fn edge_param(&self, mesh: &EditMesh, (a, b): (usize, usize), pt: [f32; 2]) -> Option<f32> {
        let pr = self.proj(self.vp?);
        let l = pr.line(self.cube_t(*mesh.pos.get(a)?), self.cube_t(*mesh.pos.get(b)?))?;
        let (d, e) = ([pt[0] - l[0], pt[1] - l[1]], [l[2] - l[0], l[3] - l[1]]);
        let len2 = e[0] * e[0] + e[1] * e[1];
        (len2 > 4.0).then(|| (d[0] * e[0] + d[1] * e[1]) / len2)
    }

    /// Loop cut hover: the visible edge nearest the cursor (within 75 units, like Blender) that belongs to
    /// a quad, so a ring can run through it. Edges of faces turned away or hidden behind other faces in
    /// solid view are not candidates.
    fn pick_ring_edge(&self, mesh: &EditMesh, pt: [f32; 2]) -> Option<(usize, usize)> {
        let pr = self.proj(self.vp?);
        let verts: Vec<V3> = mesh.pos.iter().map(|q| self.cube_t(*q)).collect();
        let wn = forge_geometry::normals::outward_face_normals(&verts, &mesh.faces);
        let occ = self.occluder_of(&pr, mesh);
        let see = |p: V3| occ.as_ref().is_none_or(|o| o.point_visible(&pr, p));
        let mut quad: std::collections::HashMap<(usize, usize), bool> = std::collections::HashMap::new();
        let mut order: Vec<(usize, usize)> = vec![];
        for (i, f) in mesh.faces.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |acc, k| add(acc, verts[*k])), 1.0 / f.len().max(1) as f32);
            let front = if pr.ortho { dot(wn[i], pr.b.ph) > 0.0 } else { dot(wn[i], sub(pr.e, cen)) > 0.0 };
            if !(front || self.view.xray) {
                continue;
            }
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                let k = (a.min(b), a.max(b));
                let q = quad.entry(k).or_insert_with(|| {
                    order.push((a, b));
                    false
                });
                *q |= f.len() == 4;
            }
        }
        let mut best: Option<((usize, usize), f32)> = None;
        for (a, b) in order {
            if !quad[&(a.min(b), a.max(b))] {
                continue;
            }
            let (pa, pb) = (verts[a], verts[b]);
            if occ.is_some() && !(see(pa) || see(pb) || see(mul(add(pa, pb), 0.5))) {
                continue;
            }
            let Some(l) = pr.line(pa, pb) else { continue };
            let (d, e) = ([pt[0] - l[0], pt[1] - l[1]], [l[2] - l[0], l[3] - l[1]]);
            let t = ((d[0] * e[0] + d[1] * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-6)).clamp(0.0, 1.0);
            let dist = (d[0] - e[0] * t).hypot(d[1] - e[1] * t);
            if dist <= 75.0 && best.is_none_or(|x| dist < x.1) {
                best = Some(((a, b), dist));
            }
        }
        best.map(|x| x.0)
    }

    /// Left click / Enter / Space during a modal. A loop cut's first click starts the slide; anything
    /// else confirms.
    pub(crate) fn modal_confirm(&mut self, key: bool) {
        let mouse = self.mouse;
        if let Some(m) = self.modal.as_mut() {
            if let Some(p) = m.pre.as_mut() {
                if p.kind == 'l' && p.phase == 0 && !key && p.edge.is_some() {
                    p.phase = 1;
                    m.start = mouse;
                    return self.edit_op_update();
                }
            }
        }
        self.modal_end(true);
    }

    /// Right click / Esc during a modal. In a loop cut's slide the loop stays in the middle (the cut is
    /// kept, like Blender); everywhere else it cancels.
    pub(crate) fn modal_cancel(&mut self) {
        if let Some(p) = self.modal.as_mut().and_then(|m| m.pre.as_mut()) {
            if p.kind == 'l' && p.phase == 1 {
                p.phase = 2;
                self.edit_op_update();
                return self.modal_end(true);
            }
        }
        self.modal_end(false);
    }

    /// Wheel / Up / Down while a loop cut (cuts) or a bevel (segments) is running: one more or one fewer.
    pub(crate) fn modal_step(&mut self, delta: i32) {
        let Some(p) = self.modal.as_mut().and_then(|m| m.pre.as_mut()) else { return };
        if p.kind == 'l' || p.kind == 'b' {
            p.n = (p.n as i32 + delta).clamp(1, 32) as usize;
            self.edit_op_update();
        }
    }

    /// Esc during an inset / bevel / loop cut: the mesh goes back exactly as it was.
    pub(crate) fn edit_op_restore(&mut self, pre: &EditPre) {
        self.ed.mesh.pos = pre.mesh.pos.clone();
        self.ed.mesh.faces = pre.mesh.faces.clone();
        self.ed.mesh.creases = pre.mesh.creases.clone();
        self.ed.select = pre.sel.clone();
        self.ed.mode = pre.sel_mode;
    }
}
