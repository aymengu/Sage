//! Edit-mode modeling tools: extrude (E), inset (I), bevel (Ctrl B) and loop cut (Ctrl R).
//!
//! The topology work lives in `forge_geometry::EditMesh`. Inset, bevel and loop cut run as a modal:
//! every mouse move rebuilds the result from the mesh as it was when the tool started, so the amount
//! can go up and down freely, and Esc simply puts that mesh back.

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
            _ => probe.loop_cut(&sel, 1, 0.5),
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
            pre: Some(Box::new(EditPre { mesh, sel, sel_mode: self.ed.mode, kind, n: 1, unit, status: String::new() })),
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
                // Mouse right slides toward the left of the chain, mouse left toward the right.
                let t = (dx / 300.0).clamp(-0.99, 0.99);
                let edges = pre.sel.edges_in(&pre.mesh);
                let r = work.edge_slide(&edges, t);
                (r, format!("Edge Slide    {:+.0}%    (mouse left / right)", t * 100.0))
            }
            _ => {
                let f = if pre.n == 1 { (0.5 + dx / 400.0).clamp(0.02, 0.98) } else { 0.5 };
                let s = if pre.n == 1 { format!("Loop Cut    1 cut at {:.0}%    (wheel / Up / Down: more cuts)", f * 100.0) } else { format!("Loop Cut    {} cuts    (wheel / Up / Down to change)", pre.n) };
                (work.loop_cut(&pre.sel, pre.n, f), s)
            }
        };
        // Inset keeps the picked faces in place; the other tools select what they created.
        let kept = if pre.kind == 'i' { pre.sel.faces.clone() } else { BTreeSet::new() };
        match res {
            // Edge slide moves vertices only: the selection stays exactly as it was.
            Ok(_) if pre.kind == 'e' => self.ed.mesh.pos = work.pos,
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
        }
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
