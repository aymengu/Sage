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
use forge_geometry::slide_pick::{pick_slide_vertex, slide_amount, vertex_slide_pick};
use forge_geometry::{EditMesh, Picked, SlideVert};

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
    /// Loop cut: Even (E) and Flipped (F): the loops sit the same distance from one side of the edge on every quad of the ring.
    pub(crate) even: bool,
    pub(crate) flip: bool,
    /// Edge / vertex slide: the slide line of the vertex nearest the mouse (drawn yellow, with a white dot).
    pub(crate) guide: Option<SlideGuide>,
    /// Edge / vertex slide: what the mouse was reading last time (the vertex, or the vertex and the far end
    /// of its edge), so the choice only changes when another is clearly nearer (no popping).
    pub(crate) sticky: Option<(usize, usize)>,
}

/// The slide line Blender draws while sliding, in mesh space: the active vertex and where it ends up at the two ends.
#[derive(Clone, Copy)]
pub(crate) struct SlideGuide {
    pub(crate) v: V3,
    pub(crate) neg: V3,
    pub(crate) pos: V3,
}

impl Blender {
    pub(crate) fn edit_mesh(&self) -> EditMesh {
        EditMesh { pos: self.ed.mesh.pos.clone(), faces: self.ed.mesh.faces.clone(), creases: self.ed.mesh.creases.clone(), loose: self.ed.mesh.loose.clone() }
    }

    /// Takes an operation's result. `sel` are the vertices it wants selected; `faces` are faces that kept
    /// their place (extrude, inset), which in edge and face mode say more precisely what stays selected.
    pub(crate) fn put_edit_mesh(&mut self, m: EditMesh, sel: &[usize], faces: &BTreeSet<usize>) {
        self.pick_last = None;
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
        // Loose points (extrude / duplicate of vertices) only show in vertex mode.
        if self.ed.select.edges.is_empty() && self.ed.select.faces.is_empty() && !sel.is_empty() {
            self.ed.mode = SelectMode::Vertex;
        }
        // Face mode cannot show a bare loop or edge (loop cut): drop to edge mode so the selection stays visible.
        if self.ed.mode == SelectMode::Face && self.ed.select.faces.is_empty() && !sel.is_empty() {
            self.ed.mode = SelectMode::Edge;
        }
        self.ed.mesh.pos = m.pos;
        self.ed.mesh.faces = m.faces;
        self.ed.mesh.creases = m.creases;
        self.ed.mesh.loose = m.loose;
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

    /// Shift D: copies the selected faces as a separate piece (or the selected points, when no face is
    /// picked) and starts a move on the copy. Duplicate and move are ONE undo step; Esc takes both back.
    pub(crate) fn duplicate_sel(&mut self) {
        if !self.edit {
            return self.duplicate_object_move();
        }
        // The mesh is copied ONCE (`back`, for Esc); the duplicate then works on the working mesh itself, taken out
        // for the call (it appends in place and only fails before it changes anything), so there is no second and
        // third whole-mesh copy as there used to be.
        let back = Box::new((self.ed.mesh.clone(), self.ed.select.clone(), self.ed.mode));
        let mut m = std::mem::take(&mut self.ed.mesh);
        match m.duplicate(&self.ed.select) {
            Err(e) => {
                self.ed.mesh = m;
                self.say(e)
            }
            Ok((new, faces)) => {
                self.ed.checkpoint();
                self.put_edit_mesh(m, &new, &faces);
                self.modal_begin('g');
                let Some(mo) = self.modal.as_mut() else { return self.commit_edit("Duplicate", None) };
                mo.back = Some(back);
                mo.label = "Duplicate";
                self.modal_update();
                self.say("Duplicate - X / Y / Z axis, click or Enter confirm, Esc cancel");
            }
        }
    }

    /// Ctrl X in Edit Mode: dissolve the selected edges (merge the faces on both sides), or in vertex mode the selected two-edge vertices.
    /// Loose geometry in the selection is deleted first: picked loose edges (edge mode), or in vertex mode the loose edges leaving picked
    /// vertices and picked lone points. One undo step.
    pub(crate) fn dissolve_selected(&mut self) {
        if !self.edit {
            return self.say("Dissolve works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        // Loose edges and lone points go first (no renumbering, so the picked indices stay valid for the dissolve below).
        let (verts, edges) = match self.ed.mode {
            SelectMode::Vertex => (self.ed.select.verts.clone(), BTreeSet::new()),
            SelectMode::Edge => (vec![], self.ed.select.edges.clone()),
            SelectMode::Face => (vec![], BTreeSet::new()),
        };
        let gone = m.remove_loose(&verts, &edges);
        // Vertex mode dissolves the two-edge vertices (what dissolving a loop leaves behind), edge mode the edges,
        // face mode merges the picked faces (only the edges between two picked faces go).
        let res = match self.ed.mode {
            SelectMode::Vertex => m.dissolve_vertices(&self.ed.select.verts),
            SelectMode::Edge => m.dissolve_edges(&self.ed.select),
            SelectMode::Face => m.dissolve_faces(&self.ed.select.faces),
        };
        // Nothing to dissolve is fine when loose geometry went: free points are dropped and the rest stays picked.
        let res = match res {
            Err(_) if gone > 0 => Ok(m.compact(&[])),
            other => other,
        };
        match res {
            Err(e) => self.say(e),
            Ok(new) => {
                self.ed.checkpoint();
                self.put_edit_mesh(m, &new, &BTreeSet::new());
                self.commit_edit(if gone > 0 { "Delete" } else { "Dissolve" }, None);
                if gone > 0 {
                    self.say(format!("Deleted {gone} loose edge(s) / point(s)"));
                } else {
                    self.say("Dissolved the selection");
                }
            }
        }
    }

    /// F in Edit Mode: a closed loop of picked loose edges becomes a face (and the view switches to face mode so it
    /// stays picked), or two picked points get a loose edge between them. One undo step.
    pub(crate) fn fill_selected(&mut self) {
        if !self.edit {
            return self.say("Fill works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        match m.fill(&self.ed.select) {
            Err(e) => self.say(e),
            Ok((keep, faces)) => {
                self.ed.checkpoint();
                let made = if faces.is_empty() { "Joined two points with an edge".to_string() } else { format!("Filled {} face(s)", faces.len()) };
                self.put_edit_mesh(m, &keep, &faces);
                self.commit_edit("Fill", None);
                self.say(made);
            }
        }
    }

    /// Edit > Make Round: the picked closed ring of points becomes a flat, evenly spaced circle (a loop cut or an
    /// inset's rim; the faces around it follow). No key: O is proportional editing. One undo step.
    pub(crate) fn make_round_selected(&mut self) {
        if !self.edit {
            return self.say("Make Round works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        match m.make_round(&self.ed.select) {
            Err(e) => self.say(e),
            Ok(ring) => {
                self.ed.checkpoint();
                self.put_edit_mesh(m, &ring, &BTreeSet::new());
                self.commit_edit("Make Round", None);
                self.say("Made the ring round");
            }
        }
    }

    /// The 3D cursor in the edited mesh's own space (the cursor is a world place, the mesh sits at its object's pose).
    /// A mesh that cannot be inverted (zero scale) gives NaN, which the merge refuses.
    pub(crate) fn cursor_in_mesh_space(&self) -> V3 {
        let world = self.proj.doc().pose_at(self.objs[self.mesh_slot], self.frame).map_or(Mat4::IDENTITY, |t| t.matrix());
        world.inverse().transform_point3(Vec3::from(self.cursor)).to_array()
    }

    /// M in Edit Mode: open the Merge popup under the mouse (Blender's). Only in Edit Mode.
    pub(crate) fn open_merge_menu(&mut self) {
        if !self.edit {
            return self.say("Merge works in Edit Mode");
        }
        // The first row sits under the mouse, like Blender's popup remembers where you were.
        self.menu = Some((MERGE_MENU, self.mouse[0] - 24.0, self.mouse[1] - 40.0));
    }

    /// The Merge popup's items (Merge at Center / At Cursor / Collapse / At First / At Last): join the selected
    /// vertices into one, as one undo step. At First / At Last use the lowest / highest-numbered selected vertex
    /// (the selection has no history yet).
    pub(crate) fn merge_selected(&mut self, at: MergeAt) {
        if !self.edit {
            return self.say("Merge works in Edit Mode");
        }
        let mut m = self.edit_mesh();
        match m.merge_vertices_at(&self.ed.select.verts, at) {
            Err(e) => self.say(e),
            Ok(new) => {
                self.ed.checkpoint();
                self.ed.mode = SelectMode::Vertex;
                self.put_edit_mesh(m, &new, &BTreeSet::new());
                self.commit_edit("Merge", None);
                self.say(match at {
                    MergeAt::Center => "Merged at center",
                    MergeAt::Point(_) => "Merged at cursor",
                    MergeAt::First => "Merged at first",
                    MergeAt::Last => "Merged at last",
                    MergeAt::Collapse => "Collapsed",
                });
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
            'e' => Self::slide_plan(&mesh, &sel, self.ed.mode).map(|_| vec![]),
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
            others: vec![],
            prop: None,
            pre: Some(Box::new(EditPre { mesh, sel, sel_mode: self.ed.mode, kind, n: 1, unit, status: String::new(), edge: None, phase: 0, even: false, flip: false, guide: None, sticky: None })),
            back: None,
            label: "",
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
        let mut new_guide: Option<SlideGuide> = None;
        let mut new_sticky = pre.sticky;
        // Slide constraint: along the edges, or over the surface (Tab flips it for the rest of this slide, Alt while held).
        let surface = matches!(pre.kind, 'e' | 'v') && self.slide_surface != self.slide_alt;
        let (res, status) = match pre.kind {
            'e' | 'v' if surface => {
                let mut verts: Vec<usize> = (0..pre.mesh.pos.len()).filter(|k| pre.sel.verts.get(*k).copied().unwrap_or(false)).collect();
                for (a, b) in pre.sel.edges_in(&pre.mesh) {
                    verts.extend([a, b]);
                }
                verts.sort_unstable();
                verts.dedup();
                match self.vp {
                    None => (Err(String::new()), String::new()),
                    Some(area) => {
                        let pr = self.proj(area);
                        let delta = [self.mouse[0] - m.start[0], self.mouse[1] - m.start[1]];
                        for (v, p) in pre.mesh.surface_slide(&verts, delta, |p| self.screen_of(&pr, p)) {
                            work.pos[v] = p;
                        }
                        (Ok(vec![]), "Surface Slide".to_string())
                    }
                }
            }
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
                // Blender: the plan gives every chain vertex its two slide vectors; the vertex nearest the
                // mouse sets the range, and where the mouse is along its slide line is the amount.
                match Self::slide_plan(&pre.mesh, &pre.sel, pre.sel_mode) {
                    Err(e) => (Err(e), String::new()),
                    Ok(mut plan) => {
                        let (t, guide, active) = self.edge_slide_amount(&pre.mesh, &mut plan, pre.sticky.map(|s| s.0));
                        work.apply_edge_slide(&plan, t);
                        new_guide = guide;
                        new_sticky = active.map(|a| (a, a));
                        (Ok(vec![]), format!("Edge Slide: {t:.4}"))
                    }
                }
            }
            'v' => {
                let verts: Vec<usize> = (0..pre.mesh.pos.len()).filter(|k| pre.sel.verts[*k]).collect();
                match self.vertex_slide_read(&pre.mesh, &verts, pre.sticky) {
                    None => (Err(String::new()), String::new()),
                    Some((moves, guide, t, active)) => {
                        new_guide = Some(guide);
                        new_sticky = Some(active);
                        (work.vertex_slide(&moves).map(|_| vec![]), format!("Vertex Slide: {t:.4}"))
                    }
                }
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
                let mut cuts = if pre.n == 1 { "1 cut".to_string() } else { format!("{} cuts", pre.n) };
                if pre.even {
                    cuts.push_str(if pre.flip { ", even, flipped" } else { ", even" });
                }
                let st = match (pre.phase, hover) {
                    (_, None) => "Loop Cut    point at a face    (right-click / Esc: cancel)".to_string(),
                    (0, _) => format!("Loop Cut    {cuts}    (wheel / Up / Down: cuts, E: even, F: flip, click: slide, right-click: cancel)"),
                    _ => format!("Loop Cut    {cuts}    Slide {:+.0}%    (E: even, F: flip, click: confirm, right-click / Esc: keep centred)", slide * 100.0),
                };
                match hover {
                    Some((a, b)) => (work.loop_cut_ring_opts(a, b, pre.n, slide, pre.even, pre.flip), st),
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
                self.ed.mesh.loose = mesh.loose;
                self.ed.select = sel;
            }
        }
        if let Some(p) = self.modal.as_mut().and_then(|m| m.pre.as_mut()) {
            p.status = status;
            p.guide = new_guide;
            p.sticky = new_sticky;
            if p.kind == 'l' && p.phase == 0 {
                p.edge = new_edge;
            }
        }
    }

    /// G G and T in Edit Mode: Edge Slide, except in vertex select mode with no two picked vertices
    /// joined by an edge (or a selection Edge Slide cannot take, like a fork), where it is Vertex Slide.
    /// Two neighbouring picked vertices are an edge: they slide exactly like that edge in edge mode.
    /// What Edge Slide moves for this selection. In face mode with two or more faces picked the whole patch
    /// slides as if it were ONE face (`EditMesh::region_slide_plan`); otherwise the picked edges slide.
    pub(crate) fn slide_plan(mesh: &EditMesh, sel: &Selection, mode: SelectMode) -> Result<Vec<SlideVert>, String> {
        if mode == SelectMode::Face && sel.faces.len() >= 2 {
            if let Ok(plan) = mesh.region_slide_plan(&sel.faces) {
                return Ok(plan);
            }
        }
        mesh.edge_slide_plan(&sel.edges_in(mesh))
    }

    /// Ctrl C in Edit Mode: copies the selected faces (one patch with one outline, e.g. an inset / extruded-in
    /// panel) for Ctrl V.
    pub(crate) fn copy_detail_selected(&mut self) {
        if !self.edit {
            return self.say("Copy works in Edit Mode");
        }
        match self.edit_mesh().copy_detail(&self.ed.select.faces) {
            Err(e) => self.say(e),
            Ok(d) => {
                let n = d.faces.len();
                let (name, fresh) = self.clipboard.copy(d);
                self.clipboard.open = true;
                self.say(&format!("Copied {name} ({n} faces){}: select faces and press Ctrl V", if fresh { "" } else { ", it was already in the clipboard" }));
            }
        }
    }

    /// Ctrl V in Edit Mode: puts the copied patch on every selected face, welded to the face's corners,
    /// following its normal and adapting to its size and shape. One undo step; the new faces are selected.
    pub(crate) fn paste_detail_selected(&mut self) {
        if !self.edit {
            return self.say("Paste works in Edit Mode");
        }
        let Some(item) = self.clipboard.hist.current().cloned() else { return self.say("Paste: nothing copied yet (Ctrl C on a patch of faces)") };
        let clip = item.detail;
        let mut m = self.edit_mesh();
        match m.paste_detail(&clip, &self.ed.select.faces) {
            Err(e) => self.say(e),
            Ok((ids, skipped)) => {
                self.ed.checkpoint();
                self.ed.mode = SelectMode::Face;
                let faces: BTreeSet<usize> = ids.iter().copied().collect();
                self.put_edit_mesh(m, &[], &faces);
                self.commit_edit("Paste Detail", None);
                self.say(&if skipped == 0 { format!("Pasted {}", item.name) } else { format!("Pasted {} ({skipped} faces skipped: different corner count)", item.name) });
            }
        }
    }

    pub(crate) fn start_slide(&mut self) {
        self.slide_surface = false;
        self.slide_alt = false;
        let mut kind = 'e';
        let mesh = self.edit_mesh();
        let edge_ok = Self::slide_plan(&mesh, &self.ed.select, self.ed.mode).is_ok();
        if !edge_ok {
            kind = 'v';
            // Faces / edges Edge Slide cannot take (a forked selection, like a whole inset / extruded-in
            // panel with its walls): slide the selection as one shape over the surface instead.
            if self.ed.mode != SelectMode::Vertex && self.ed.select.verts.iter().any(|x| *x) {
                self.slide_surface = true;
            }
        }
        self.edit_op_start(kind);
    }

    fn screen_of(&self, pr: &Proj, p: V3) -> Option<[f32; 2]> {
        let q = pr.q(self.cube_t(p));
        pr.ok(q).then(|| pr.s(q))
    }

    /// Blender's edge slide amount: every slide vertex has a screen segment from where it would end at
    /// -1 to where it would end at +1; the vertex whose segment is nearest the mouse (kept from last time
    /// unless another is clearly nearer, and never an end-on segment) is the active one, the mouse is
    /// projected on that segment's line, and its own position on it is 0, the ends -1 / +1 (so the amount
    /// follows where the mouse IS, not how far it moved, and the mouse can be anywhere). Separate chains
    /// are turned to slide the same way on screen as the active one (`align_slide_chains`), which changes
    /// `plan`. Returns the amount, the guide and the active vertex.
    fn edge_slide_amount(&self, mesh: &EditMesh, plan: &mut [SlideVert], sticky: Option<usize>) -> (f32, Option<SlideGuide>, Option<usize>) {
        let Some(area) = self.vp else { return (0.0, None, None) };
        let pr = self.proj(area);
        let project = |p: V3| self.screen_of(&pr, p);
        let Some(active) = pick_slide_vertex(mesh, plan, self.mouse, sticky, project) else { return (0.0, None, None) };
        mesh.align_slide_chains(plan, active, project);
        let Some(sv) = plan.iter().find(|s| s.v == active) else { return (0.0, None, None) };
        let o = mesh.pos[sv.v];
        let guide = SlideGuide { v: o, neg: add(o, sv.neg), pos: add(o, sv.pos) };
        let (Some(so), Some(sa), Some(sb)) = (project(o), project(guide.neg), project(guide.pos)) else { return (0.0, Some(guide), Some(active)) };
        (slide_amount(self.mouse, so, sa, sb), Some(guide), Some(active))
    }

    /// Blender's vertex slide (see `forge_geometry::slide_pick::vertex_slide_pick`): the edge of the picked
    /// vertices nearest the mouse is the active one, the mouse's place along it is the amount, the other
    /// picked vertices follow along their edge that points the same way. Returns the moves, the guide, the
    /// amount and the active edge.
    fn vertex_slide_read(&self, mesh: &EditMesh, verts: &[usize], sticky: Option<(usize, usize)>) -> Option<(Vec<(usize, usize, f32)>, SlideGuide, f32, (usize, usize))> {
        let area = self.vp?;
        let pr = self.proj(area);
        let r = vertex_slide_pick(mesh, verts, self.mouse, sticky, |p| self.screen_of(&pr, p))?;
        let guide = SlideGuide { v: mesh.pos[r.active.0], neg: mesh.pos[r.active.0], pos: mesh.pos[r.active.1] };
        Some((r.moves, guide, r.amount, r.active))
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
        let verts: Vec<V3> = self.cube_world(&mesh.pos);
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
        self.ed.mesh.loose = pre.mesh.loose.clone();
        self.ed.select = pre.sel.clone();
        self.ed.mode = pre.sel_mode;
    }
}
