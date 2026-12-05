//! Picking, edit-mode selection, G/R/S modal transforms, sculpting, gizmo.

use crate::app::MoveOther;
use crate::prelude::*;
use super::occlude::Occluder;
use forge_geometry::Region;

impl Blender {
    pub(crate) fn pick(&self, r: R4, p: [f32; 2]) -> Option<usize> {
        let pr = self.proj(r);
        let mut best: Option<(usize, f32)> = None;
        let mut offer = |i: usize, z: f32| {
            if best.is_none_or(|b| z < b.1) {
                best = Some((i, z));
            }
        };
        if let Some((i, z)) = self.pick_mesh(&pr, p) {
            offer(i, z);
        }
        if self.visible(2) && !self.view.cam {
            let q = pr.q(self.obj_pos(2));
            if pr.ok(q) {
                let s = pr.s(q);
                let rr = (0.22 * pr.fp / if pr.ortho { pr.dist } else { q[2] }).max(4.0);
                if (s[0] - p[0]).hypot(s[1] - p[1]) <= (rr * 2.2).max(10.0) {
                    offer(2, q[2] - 50.0);
                }
            }
        }
        if self.visible(0) && !self.view.cam {
            let (y, pi, _) = self.cam_orient();
            let cb = basis(y, pi);
            let k = |a: f32, b: f32, z: f32| [0, 1, 2].map(|i| self.obj_pos(0)[i] + cb.r[i] * a + cb.u[i] * b + cb.f[i] * z);
            let pts = [k(0., 0., 0.), k(-0.75, 0.42, 1.4), k(0.75, 0.42, 1.4), k(0.75, -0.42, 1.4), k(-0.75, -0.42, 1.4)];
            let sp: Vec<[f32; 2]> = pts.iter().filter_map(|q| pr.pt(*q)).collect();
            if sp.len() == 5 {
                let (x0, x1) = (sp.iter().map(|a| a[0]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[0]).fold(f32::MIN, f32::max));
                let (y0, y1) = (sp.iter().map(|a| a[1]).fold(f32::MAX, f32::min), sp.iter().map(|a| a[1]).fold(f32::MIN, f32::max));
                if p[0] >= x0 - 2.0 && p[0] <= x1 + 2.0 && p[1] >= y0 - 2.0 && p[1] <= y1 + 2.0 {
                    offer(0, pr.q(self.obj_pos(0))[2] - 50.0);
                }
            }
        }
        best.map(|b| b.0)
    }

    // ── edit mode ──
    /// The cached overlay of the edit mesh in this view; ask it for `topo` (visible points, visible edges). Handing
    /// out the shared entry instead of a copy keeps a click on a 100k face mesh from cloning every edge.
    pub(crate) fn edit_topo(&self, pr: &Proj) -> std::rc::Rc<super::overlay_cache::EditOverlay> {
        self.edit_overlay(pr)
    }

    /// The vertices and edges of the faces that face the camera. With an occluder (solid view) anything
    /// hidden behind another face is left out, so picking and drawing agree with what is on screen.
    pub(crate) fn edit_topo_with(&self, pr: &Proj, verts: &[V3], occ: Option<&Occluder>) -> (Vec<bool>, Vec<(usize, usize)>) {
        let see = |p: V3| occ.is_none_or(|o| o.point_visible(pr, p));
        // Hidden by depth only (or not at all): no face normals needed, every point tested once, the edge list kept
        // per topology (`forge_geometry::edit_visibility`).
        if occ.is_some() || self.view.xray {
            let (_, faces_key) = self.edit_mesh_fp();
            let edges = forge_geometry::edit_visibility::unique_face_edges_cached(&self.ed.mesh.faces, faces_key);
            return forge_geometry::edit_visibility::visible_topology(
                verts.len(),
                &edges,
                &self.ed.mesh.loose,
                |k| see(verts[k]),
                |a, b| see(mul(add(verts[a], verts[b]), 0.5)),
            );
        }
        // No occluder outside X-ray (no viewport yet): only what faces the camera.
        let mut vis = vec![false; self.ed.mesh.pos.len()];
        let wn = self.world_normals(verts);
        let mut seen: forge_geometry::fast::FastSet<(usize, usize)> = Default::default();
        let mut edges = vec![];
        for (i, f) in self.ed.mesh.faces.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, k| add(a, verts[*k])), 1.0 / f.len().max(1) as f32);
            let n = wn[i];
            let front = if pr.ortho { dot(n, pr.b.ph) > 0.0 } else { dot(n, sub(pr.e, cen)) > 0.0 };
            // Hidden by depth (the occluder), not by which way the face points: the back of a wall seen from
            // behind still shows its edges and points.
            if !front {
                continue;
            }
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                if see(verts[a]) {
                    vis[a] = true;
                }
                if seen.insert((a.min(b), a.max(b))) {
                    edges.push((a, b));
                }
            }
        }
        // Loose edges (a line out of an extruded vertex) are drawn and picked like face edges, unless hidden.
        for (a, b) in &self.ed.mesh.loose {
            if *a < verts.len() && *b < verts.len() && seen.insert((*a, *b)) {
                edges.push((*a, *b));
            }
        }
        // A point that belongs to no face (an end of a loose edge, or a lone duplicated point) is drawn and
        // picked like any other, unless a face hides it.
        let mut in_face = vec![false; vis.len()];
        for f in &self.ed.mesh.faces {
            for k in f {
                if let Some(b) = in_face.get_mut(*k) {
                    *b = true;
                }
            }
        }
        for k in 0..vis.len() {
            if !in_face[k] && see(verts[k]) {
                vis[k] = true;
            }
        }
        (vis, edges)
    }

    /// The visible vertex nearest to `pt` within the click radius.
    fn vert_at(&self, pr: &Proj, vis: &[bool], pt: [f32; 2]) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for k in 0..self.ed.mesh.pos.len() {
            if !vis[k] {
                continue;
            }
            let q = pr.q(self.cube_t(self.ed.mesh.pos[k]));
            if !pr.ok(q) {
                continue;
            }
            let s = pr.s(q);
            let dd = (s[0] - pt[0]).hypot(s[1] - pt[1]);
            if dd <= PICK_VERT_RADIUS && best.is_none_or(|b| dd < b.1) {
                best = Some((k, dd));
            }
        }
        best.map(|b| b.0)
    }

    /// The element under `pt` in the current select mode, as a path end.
    fn pick_at(&self, pr: &Proj, vis: &[bool], pt: [f32; 2]) -> Option<Pick> {
        match self.ed.mode {
            SelectMode::Vertex => self.vert_at(pr, vis, pt).map(Pick::Vert),
            SelectMode::Edge => self.edge_at(pr, pt).map(|(a, b)| Pick::Edge(a.min(b), a.max(b))),
            SelectMode::Face => self.face_at(pr, pt).map(Pick::Face),
        }
    }

    /// Is `p` still picked in the selection (so it can start a path)?
    fn pick_is_selected(&self, p: Pick) -> bool {
        match p {
            Pick::Vert(v) => self.ed.select.verts.get(v).copied().unwrap_or(false),
            Pick::Edge(a, b) => self.ed.select.edges.contains(&(a, b)),
            Pick::Face(f) => self.ed.select.faces.contains(&f),
        }
    }

    pub(crate) fn edit_click(&mut self, r: R4, pt: [f32; 2], shift: bool, ctrl: bool) {
        let pr = self.proj(r);
        let topo = self.edit_topo(&pr);
        let vis = &topo.topo(self, &pr).0;
        let best = self.vert_at(&pr, &vis, pt);
        let mesh = self.edit_mesh();
        // Shift toggles; Ctrl takes the item out of the selection (the Subtract mode of the select tools), the rest
        // stays picked; a plain click replaces the selection.
        let keep = shift || ctrl;
        let base = if keep { self.ed.select.clone() } else { Selection::none(self.ed.mesh.pos.len()) };
        match self.ed.mode {
            SelectMode::Vertex => match best {
                Some(k) if ctrl => self.ed.select = base.remove_vert(&mesh, k),
                Some(k) => self.ed.select = base.toggle_vert(&mesh, k),
                None => self.ed.select = base,
            },
            SelectMode::Edge => match self.edge_at(&pr, pt) {
                Some((a, b)) if ctrl => self.ed.select = base.remove_edge(&mesh, a, b),
                Some((a, b)) => self.ed.select = base.toggle_edge(&mesh, a, b),
                None => self.ed.select = base,
            },
            SelectMode::Face => match self.face_at(&pr, pt) {
                Some(f) if ctrl => self.ed.select = base.remove_face(&mesh, f),
                Some(f) => self.ed.select = base.toggle_face(&mesh, f),
                None => self.ed.select = base,
            },
        }
        // The element clicked last starts the next Ctrl+click path.
        if !ctrl {
            self.pick_last = self.pick_at(&pr, &vis, pt);
        }
    }

    /// Ctrl+click: select the shortest path from the element picked last to the one under the mouse (vertex, edge or
    /// face, by the select mode), added to the selection; Ctrl+Shift+click takes the path out. With no start yet
    /// the clicked element is just picked and becomes the start. Turns cost a little (`forge_geometry::path`), so
    /// the path runs straight along a loop instead of zig-zagging, and the same click always gives the same path.
    pub(crate) fn edit_path_click(&mut self, r: R4, pt: [f32; 2], remove: bool) {
        let pr = self.proj(r);
        let topo = self.edit_topo(&pr);
        let vis = &topo.topo(self, &pr).0;
        let Some(to) = self.pick_at(&pr, &vis, pt) else { return self.say("Nothing under the mouse") };
        let mesh = self.edit_mesh();
        let from = self.pick_last.filter(|p| self.pick_is_selected(*p) || remove);
        let next = match from {
            Some(from) => match self.ed.select.path_to(&mesh, from, to, remove) {
                Some(s) => s,
                None => return self.say("No path between those (not connected)"),
            },
            None => {
                let base = self.ed.select.clone();
                match to {
                    Pick::Vert(v) => base.toggle_vert(&mesh, v),
                    Pick::Edge(a, b) => base.toggle_edge(&mesh, a, b),
                    Pick::Face(f) => base.toggle_face(&mesh, f),
                }
            }
        };
        self.ed.select = next;
        self.pick_last = Some(to);
        self.say(if remove { "Path taken out" } else if from.is_some() { "Shortest path" } else { "Ctrl+click another element for the path" });
    }

    /// Alt+click: the loop through the edge under the mouse (a smart edge loop that also goes on through irregular
    /// vertices, `Selection::edge_loops_smart`; in face mode the strip of faces across that edge). Shift adds it to
    /// the selection, otherwise it replaces it. Vertex and edge mode stay as they are.
    pub(crate) fn edit_loop_click(&mut self, r: R4, pt: [f32; 2], extend: bool) {
        let pr = self.proj(r);
        let Some((a, b)) = self.edge_at(&pr, pt) else { return self.say("No edge under the mouse") };
        let mesh = self.edit_mesh();
        let e = (a.min(b), a.max(b));
        let seed = Selection::none(mesh.pos.len()).toggle_edge(&mesh, e.0, e.1);
        let base = if extend { self.ed.select.clone() } else { Selection::none(mesh.pos.len()) };
        let (next, n, what) = if self.ed.mode == SelectMode::Face {
            let strip = seed.face_loops(&mesh);
            let faces: BTreeSet<usize> = base.faces.union(&strip.faces).copied().collect();
            (Selection::from_faces(&mesh, &faces), strip.faces.len(), "faces")
        } else {
            let lp = seed.edge_loops_smart(&mesh);
            let edges: BTreeSet<(usize, usize)> = base.edges.union(&lp.edges).copied().collect();
            let sel = Selection::from_edges(&mesh, &edges);
            (sel, lp.edges.len(), "edges")
        };
        self.ed.select = next;
        self.pick_last = Some(Pick::Edge(e.0, e.1)).filter(|_| self.ed.mode != SelectMode::Vertex && self.ed.mode != SelectMode::Face);
        self.say(&format!("Loop: {n} {what}"));
    }

    /// Select what lies inside `region` (Select Box, Circle or Lasso) in the current select mode
    /// (`Selection::region_select`). `op` says how it joins the selection: Set replaces it, Extend adds,
    /// Subtract takes out. Only vertices that can be seen count (all in X-ray), like clicking.
    pub(crate) fn region_select_edit(&mut self, r: R4, region: &Region, op: SelOp) {
        let (extend, subtract) = (op == SelOp::Extend, op == SelOp::Subtract);
        let pr = self.proj(r);
        let topo = self.edit_topo(&pr);
        let vis = &topo.topo(self, &pr).0;
        let project = |v: usize| -> Option<[f32; 2]> {
            if !vis.get(v).copied().unwrap_or(false) {
                return None;
            }
            let q = pr.q(self.cube_t(self.ed.mesh.pos[v]));
            pr.ok(q).then(|| pr.s(q))
        };
        let mesh = self.edit_mesh();
        if self.ed.mode == SelectMode::Face {
            // Faces are judged by their middle and by whether most of the face can be seen, not by all their
            // corners being visible (a corner on a silhouette or a wall edge often fails the depth test, which
            // made the box pick only a few faces).
            let ov = self.edit_overlay(&pr);
            let occ = ov.occ(self, &pr);
            let all = |v: usize| -> Option<[f32; 2]> {
                let q = pr.q(self.cube_t(self.ed.mesh.pos[v]));
                pr.ok(q).then(|| pr.s(q))
            };
            let hit = Selection::none(mesh.pos.len()).region_select(&mesh, all, region, SelectMode::Face, false);
            let seen: BTreeSet<usize> = self
                .front_faces(&pr)
                .into_iter()
                .filter(|(i, p)| hit.faces.contains(i) && occ.is_none_or(|o| o.face_mostly_visible(&pr, p)))
                .map(|(i, _)| i)
                .collect();
            let faces: BTreeSet<usize> = if op == SelOp::Intersect {
                self.ed.select.faces.intersection(&seen).copied().collect()
            } else if subtract {
                self.ed.select.faces.difference(&seen).copied().collect()
            } else if extend {
                self.ed.select.faces.union(&seen).copied().collect()
            } else {
                seen
            };
            let next = Selection::from_faces(&mesh, &faces);
            self.say(&format!("Selected {} faces", next.faces.len()));
            self.ed.select = next;
            return;
        }
        if self.ed.mode == SelectMode::Edge {
            // An edge counts when any part of it is in the region, but only if it is seen (the same
            // visible edges that clicking uses), so an edge that runs over the silhouette still works.
            let topo = self.edit_topo(&pr);
            let seen: BTreeSet<(usize, usize)> = topo.topo(self, &pr).1.iter().map(|(x, y)| (*x.min(y), *x.max(y))).collect();
            let all = |v: usize| -> Option<[f32; 2]> {
                let q = pr.q(self.cube_t(self.ed.mesh.pos[v]));
                pr.ok(q).then(|| pr.s(q))
            };
            let hit = Selection::none(mesh.pos.len()).region_select(&mesh, all, region, SelectMode::Edge, false);
            let hit: BTreeSet<(usize, usize)> = hit.edges.intersection(&seen).copied().collect();
            let edges: BTreeSet<(usize, usize)> = if op == SelOp::Intersect {
                self.ed.select.edges.intersection(&hit).copied().collect()
            } else if subtract {
                self.ed.select.edges.difference(&hit).copied().collect()
            } else if extend {
                self.ed.select.edges.union(&hit).copied().collect()
            } else {
                hit
            };
            let next = Selection::from_edges(&mesh, &edges);
            self.say(&format!("Selected {} edges", next.edges.len()));
            self.ed.select = next;
            return;
        }
        let next = if op == SelOp::Intersect { self.ed.select.region_intersect(&mesh, project, region, self.ed.mode) } else if subtract { self.ed.select.region_subtract(&mesh, project, region, self.ed.mode) } else { self.ed.select.region_select(&mesh, project, region, self.ed.mode, extend) };
        let (v, e, f) = (next.vert_count(), next.edges.len(), next.faces.len());
        self.ed.select = next;
        self.say(&format!("Selected {v} vertices, {e} edges, {f} faces"));
    }

    /// The visible edge under the cursor.
    fn edge_at(&self, pr: &Proj, pt: [f32; 2]) -> Option<(usize, usize)> {
        let topo = self.edit_topo(pr);
        let mut best: Option<((usize, usize), f32)> = None;
        for (a, b) in topo.topo(self, pr).1.iter().copied() {
            let Some(l) = pr.line(self.cube_t(self.ed.mesh.pos[a]), self.cube_t(self.ed.mesh.pos[b])) else { continue };
            let (d, e) = ([pt[0] - l[0], pt[1] - l[1]], [l[2] - l[0], l[3] - l[1]]);
            let t = ((d[0] * e[0] + d[1] * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-6)).clamp(0.0, 1.0);
            let dist = (d[0] - e[0] * t).hypot(d[1] - e[1] * t);
            if dist <= PICK_EDGE_RADIUS && best.is_none_or(|x| dist < x.1) {
                best = Some(((a, b), dist));
            }
        }
        best.map(|x| x.0)
    }

    /// The faces that face the camera (all of them in X-ray), as vertex lists in world space.
    pub(crate) fn front_faces(&self, pr: &Proj) -> Vec<(usize, Vec<V3>)> {
        let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
        let wn = self.world_normals(&verts);
        let mut out = vec![];
        for (i, f) in self.ed.mesh.faces.iter().enumerate() {
            let p: Vec<V3> = f.iter().map(|k| verts[*k]).collect();
            let cen = mul(p.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / p.len().max(1) as f32);
            // Every face: what hides a face is the depth test (picking takes the nearest, tints skip hidden ones).
            let _ = (cen, &wn, pr);
            out.push((i, p));
        }
        out
    }

    /// The nearest visible face whose outline on screen contains the cursor. Faces reaching behind the
    /// camera cannot be picked.
    fn face_at(&self, pr: &Proj, pt: [f32; 2]) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, p) in self.front_faces(pr) {
            let q: Vec<V3> = p.iter().map(|v| pr.q(*v)).collect();
            if !q.iter().all(|v| pr.ok(*v)) {
                continue;
            }
            let s: Vec<[f32; 2]> = q.iter().map(|v| pr.s(*v)).collect();
            let mut inside = false;
            for k in 0..s.len() {
                let (a, b) = (s[k], s[(k + 1) % s.len()]);
                if (a[1] > pt[1]) != (b[1] > pt[1]) && pt[0] < a[0] + (pt[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                    inside = !inside;
                }
            }
            // Depth of the face's plane right under the cursor (not the face's average depth: a big wall's
            // middle can be farther than a small face in front of it).
            let mut avg = q.iter().map(|v| v[2]).sum::<f32>() / q.len().max(1) as f32;
            let mut nv = [0.0_f32; 3];
            for k in 0..q.len() {
                let (a, b) = (q[k], q[(k + 1) % q.len()]);
                nv = add(nv, [(a[1] - b[1]) * (a[2] + b[2]), (a[2] - b[2]) * (a[0] + b[0]), (a[0] - b[0]) * (a[1] + b[1])]);
            }
            let plane = dot(nv, q[0]);
            let dir = if pr.ortho {
                let k = pr.fp / pr.dist;
                [(pt[0] - pr.cx) / k, -(pt[1] - pr.cy) / k, 0.0]
            } else {
                [(pt[0] - pr.cx) / pr.fp, -(pt[1] - pr.cy) / pr.fp, 1.0]
            };
            let z = if pr.ortho { (plane - nv[0] * dir[0] - nv[1] * dir[1]) / nv[2] } else { plane / dot(nv, dir) };
            if nv[2].abs() > 1e-9 || !pr.ortho {
                if z.is_finite() && z > 0.0 {
                    avg = z;
                }
            }
            let depth = avg;
            if inside && best.is_none_or(|x| depth < x.1) {
                best = Some((i, depth));
            }
        }
        best.map(|x| x.0)
    }

    /// 1 / 2 / 3 in Edit Mode: what a click picks.
    pub(crate) fn set_select_mode(&mut self, mode: SelectMode) {
        if !self.edit {
            return self.say("Select modes work in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        self.ed.mode = mode;
        self.ed.select = self.ed.select.to_mode(&self.edit_mesh(), mode);
        self.say(match mode {
            SelectMode::Vertex => "Vertex select",
            SelectMode::Edge => "Edge select",
            SelectMode::Face => "Face select",
        });
    }

    /// Shift L: grow the picked edges into their full edge loops (edge select mode afterwards).
    pub(crate) fn select_loops(&mut self) {
        if !self.edit {
            return self.say("Loop select works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        if self.ed.mode == SelectMode::Face {
            return self.say("Loop select needs edge or vertex select (1 / 2)");
        }
        if self.ed.select.edges.is_empty() {
            return self.say("Select an edge first");
        }
        let loops = self.ed.select.edge_loops(&self.edit_mesh());
        let n = loops.edges.len();
        self.ed.select = loops;
        self.ed.mode = SelectMode::Edge;
        self.say(&format!("Edge loop: {n} edges"));
    }

    /// Ctrl Shift L / Edit menu: grow the picked edges into their edge rings (the edges across the
    /// quads from them), or with `faces` select the face loop those rings run through.
    pub(crate) fn select_rings(&mut self, faces: bool) {
        if !self.edit {
            return self.say("Ring select works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        let from_faces = faces && self.ed.mode == SelectMode::Face && self.ed.select.faces.len() >= 2;
        if self.ed.select.edges.is_empty() {
            return self.say("Select an edge first (ring select works from edges, in vertex or edge mode; in face mode pick two adjacent faces)");
        }
        let mesh = self.edit_mesh();
        if faces {
            // Two or more picked faces in face mode: the strip through each adjacent pair.
            let loop_ = if from_faces { self.ed.select.face_loops_from_faces(&mesh) } else { self.ed.select.face_loops(&mesh) };
            if loop_.faces.is_empty() {
                return self.say("No quads to run through");
            }
            let n = loop_.faces.len();
            self.ed.select = loop_;
            self.ed.mode = SelectMode::Face;
            self.say(&format!("Face loop: {n} faces"));
        } else {
            let ring = self.ed.select.edge_rings(&mesh);
            if ring.edges.is_empty() {
                return self.say("No quads to run through");
            }
            let n = ring.edges.len();
            self.ed.select = ring;
            self.ed.mode = SelectMode::Edge;
            self.say(&format!("Edge ring: {n} edges"));
        }
    }

    /// Ctrl L: select everything connected to the current selection.
    pub(crate) fn select_linked(&mut self) {
        if !self.edit {
            return self.say("Select linked works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        if self.ed.select.vert_count() == 0 {
            return self.say("Select something first");
        }
        let mesh = self.edit_mesh();
        self.ed.select = self.ed.select.select_linked(&mesh).to_mode(&mesh, self.ed.mode);
        self.say("Selected linked");
    }

    /// Ctrl + / Ctrl - (also Edit menu): grow or shrink the selection by one ring of vertices.
    pub(crate) fn select_grow(&mut self, more: bool) {
        if !self.edit {
            return self.say("Select more / less works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        if self.ed.select.vert_count() == 0 {
            return self.say("Select something first");
        }
        let mesh = self.edit_mesh();
        let grown = if more { self.ed.select.select_more(&mesh) } else { self.ed.select.select_less(&mesh) };
        self.ed.select = grown.to_mode(&mesh, self.ed.mode);
        self.say(if more { "Selected more" } else { "Selected less" });
    }

    // ── modal G / R / S ──
    pub(crate) fn modal_start(&mut self, mode: char) {
        if self.edit {
            self.ed.checkpoint();
        }
        self.modal_begin(mode);
    }

    /// Starts the move / rotate / scale. Extrude calls this directly: it has already taken the
    /// checkpoint, so Esc can throw away the extrusion and the move together.
    pub(crate) fn modal_begin(&mut self, mode: char) {
        let nm = match mode { 'g' => "Move", 'r' => "Rotate", _ => "Scale" };
        if self.edit {
            let sel: Vec<usize> = (0..self.ed.mesh.pos.len()).filter(|k| self.ed.select.verts[*k]).collect();
            if sel.is_empty() {
                self.say("Select something first");
                return;
            }
            // No undo step yet: the mesh edit commits as one step when the move is confirmed.
            self.modal = Some(Modal { obj: false, mode, ax: -1, start: self.mouse, i: 1, pos: self.obj_pos(self.mesh_slot), rot: self.cube_rot(), scl: self.cube_scl(), cv: self.ed.mesh.pos.clone(), sel, others: vec![], prop: None, pre: None, back: None, label: "" });
        } else {
            let Some(i) = self.sel else { return };
            if !self.visible(i) {
                return;
            }
            if mode != 'g' && i != self.mesh_slot {
                self.say("Only meshes have rotation and scale");
                return;
            }
            self.begin_xf(nm);
            // G moves every selected object together (not one whose parent is selected too: it follows that parent).
            let others: Vec<MoveOther> = if mode == 'g' && !self.ancestor_selected(i) {
                let ids = self.selected_ids();
                self.sel_slots()
                    .into_iter()
                    .filter(|j| *j != i && self.exists(*j) && !self.ancestor_in(*j, &ids))
                    .map(|j| {
                        let p0 = self.obj_pos(j);
                        let par = self.parent_world(j);
                        MoveOther {
                            id: self.objs[j],
                            base: self.base_xf(j),
                            org: par.map_or(p0, |p| p.transform_point3(Vec3::from(p0)).to_array()),
                            par_inv: par.map(|p| p.inverse()),
                        }
                    })
                    .collect()
            } else {
                vec![]
            };
            self.modal = Some(Modal { obj: true, mode, ax: -1, start: self.mouse, i, pos: self.obj_pos(i), rot: self.cube_rot(), scl: self.cube_scl(), cv: self.ed.mesh.pos.clone(), sel: vec![], others, prop: None, pre: None, back: None, label: "" });
        }
        self.say(format!("{nm} - X / Y / Z axis, click or Enter confirm, Esc cancel"));
    }

    /// Runs on every mouse move of a G / R / S. The modal carries whole-mesh data (`cv`: every start point, `sel`:
    /// every moved index, `back`: a copy of the whole mesh from before an extrude / duplicate), so it must not be
    /// cloned here: cloning it made each mouse event cost O(mesh) and a duplicate move got slower with every
    /// polygon. The three are MOVED out of the modal for the length of the update and put back after it.
    pub(crate) fn modal_update(&mut self) {
        let Some(mo) = self.modal.as_mut() else { return };
        if mo.pre.is_some() {
            return self.edit_op_update();
        }
        let cv = std::mem::take(&mut mo.cv);
        let sel = std::mem::take(&mut mo.sel);
        let others = std::mem::take(&mut mo.others);
        let back = mo.back.take();
        let mut m = mo.clone();
        m.cv = cv;
        m.sel = sel;
        m.others = others;
        self.modal_move(&m);
        if let Some(mo) = self.modal.as_mut() {
            mo.cv = m.cv;
            mo.sel = m.sel;
            mo.others = m.others;
            mo.back = back;
        }
    }

    fn modal_move(&mut self, m: &Modal) {
        let Some(area) = self.vp else { return };
        let d = [self.mouse[0] - m.start[0], self.mouse[1] - m.start[1]];
        let pr = self.proj(area);
        let t = d[0] - d[1];
        if m.mode == 'g' {
            // `m.pos` is the object's own (parent-space) position; its origin in the world is what the mouse moves.
            let par = if m.obj { self.parent_world(m.i) } else { None };
            let org = par.map_or(m.pos, |p| p.transform_point3(Vec3::from(m.pos)).to_array());
            let at = if m.obj { org } else { self.obj_pos(self.mesh_slot) };
            let depth = (if pr.ortho { pr.dist } else { pr.q(at)[2] }).max(0.05);
            let k = depth / pr.fp;
            let mut w = [0, 1, 2].map(|n: usize| pr.b.r[n] * d[0] * k - pr.b.u[n] * d[1] * k);
            if m.ax >= 0 {
                for n in 0..3usize {
                    if n as i32 != m.ax {
                        w[n] = 0.0;
                    }
                }
            }
            if m.obj {
                let mut nw = add(org, w);
                if self.snap {
                    nw = nw.map(|v| (v * 4.0).round() / 4.0);
                }
                // Back into the parent's space (a child of a moved / turned parent follows the mouse in the world).
                let np = Transform::world_point_to_parent(par, Vec3::from(nw)).to_array();
                // The other selected objects move by the same world step the active one really made (snap included).
                // All of them go into the document as ONE change (`Timeline::live_transforms`), not one op each.
                let step = sub(nw, org);
                let mut items = Vec::with_capacity(m.others.len() + 1);
                let mut t = self.base_xf(m.i);
                t.translation = Vec3::from(np);
                items.push((self.objs[m.i], t));
                for o in &m.others {
                    let w = Vec3::from(add(o.org, step));
                    let mut t = o.base;
                    t.translation = o.par_inv.map_or(w, |inv| inv.transform_point3(w));
                    items.push((o.id, t));
                }
                if let Err(e) = self.tl.live_transforms(&mut self.proj, items) {
                    self.say(format!("Transform: {e}"));
                }
            } else {
                let l0 = rotinv(self.dir_to_parent(self.mesh_slot, w), self.cube_rot());
                let l = [l0[0] / self.cube_scl()[0], l0[1] / self.cube_scl()[1], l0[2] / self.cube_scl()[2]];
                for k2 in &m.sel {
                    self.ed.mesh.pos[*k2] = add(m.cv[*k2], l);
                }
                if self.gv("prop_on", 0.0) > 0.5 {
                    let rad = self.gv("prop_r", 1.5).max(0.05);
                    // The weights are worked out once per radius (they depend only on where the points started);
                    // each mouse event then only moves the points that follow. It used to compare every unpicked
                    // point with every picked one on every event.
                    let cached = self.modal.as_ref().and_then(|mo| mo.prop.as_ref()).filter(|(r, _)| *r == rad).map(|(_, w)| w.clone());
                    let w = match cached {
                        Some(w) => w,
                        None => {
                            // A new radius: points that followed the old one go back to where they started first.
                            if let Some((_, old)) = self.modal.as_ref().and_then(|mo| mo.prop.as_ref()) {
                                for (k2, _) in old.iter() {
                                    self.ed.mesh.pos[*k2] = m.cv[*k2];
                                }
                            }
                            let w = std::rc::Rc::new(forge_geometry::proportional_weights(&m.cv, &m.sel, rad));
                            if let Some(mo) = self.modal.as_mut() {
                                mo.prop = Some((rad, w.clone()));
                            }
                            w
                        }
                    };
                    for (k2, tt) in w.iter() {
                        self.ed.mesh.pos[*k2] = add(m.cv[*k2], mul(l, *tt));
                    }
                }
            }
        } else if m.obj {
            if m.mode == 'r' {
                let ax = if m.ax >= 0 { m.ax as usize } else { 2 };
                let mut rr = m.rot;
                let mut av = m.rot[ax] + t * 0.01;
                if self.snap {
                    let stp = 5.0 * D2R;
                    av = (av / stp).round() * stp;
                }
                rr[ax] = av;
                if let Some(par) = self.parent_world(m.i) {
                    // A child turns about the WORLD axis you see, whatever its parent's own turn is.
                    let mut e = [0.0_f32; 3];
                    e[ax] = 1.0;
                    let mut delta = t * 0.01;
                    if self.snap {
                        let stp = 5.0 * D2R;
                        delta = (delta / stp).round() * stp;
                    }
                    let start = Transform::from_trs_euler(Vec3::ZERO, Vec3::from(m.rot), Vec3::ONE);
                    rr = start.rotated_in_world(Some(par), Vec3::from(e), delta).euler_xyz().to_array();
                }
                self.live_xf(self.mesh_slot, None, Some(rr), None);
            } else {
                let mut f = (t * 0.005 + 1.0).max(0.01);
                if self.snap {
                    f = ((f * 10.0).round() / 10.0).max(0.1);
                }
                let mut s = m.scl;
                for n in 0..3usize {
                    if m.ax < 0 || m.ax == n as i32 {
                        s[n] = (m.scl[n] * f).clamp(0.01, 100.0);
                    }
                }
                self.live_xf(self.mesh_slot, None, None, Some(s));
            }
        } else {
            let mut cen = [0.0_f32; 3];
            for s in &m.sel {
                cen = add(cen, m.cv[*s]);
            }
            cen = mul(cen, 1.0 / m.sel.len().max(1) as f32);
            for s in &m.sel {
                let o = sub(m.cv[*s], cen);
                let nv = if m.mode == 's' {
                    let f = (t * 0.005 + 1.0).max(0.01);
                    [0, 1, 2].map(|n: usize| if m.ax < 0 || m.ax == n as i32 { o[n] * f } else { o[n] })
                } else {
                    let mut rv = [0.0_f32; 3];
                    rv[if m.ax >= 0 { m.ax as usize } else { 2 }] = t * 0.01;
                    rotv(o, rv)
                };
                self.ed.mesh.pos[*s] = add(cen, nv);
            }
        }
    }

    pub(crate) fn modal_end(&mut self, ok: bool) {
        self.fine_wait = false;
        let Some(m) = self.modal.take() else { return };
        if ok {
            // An object move is one open group since it started: close it. A mesh tool commits now.
            if m.obj {
                self.tl.seal(&mut self.proj);
                if self.proj.doc().animation(self.objs[m.i]).is_some_and(|a| !a.is_empty()) && m.mode == 'g' {
                    self.say("Moved the base position; this object has keyframes, so they still decide where it shows");
                }
            }
            if !m.obj {
                let label = if m.back.is_some() {
                    if m.label.is_empty() { "Extrude" } else { m.label }
                } else {
                    match m.mode {
                        'g' => "Move",
                        'r' => "Rotate",
                        's' => "Scale",
                        'i' => "Inset",
                        'b' => "Bevel",
                        'e' => "Edge Slide",
                        'v' => "Vertex Slide",
                        _ => "Loop Cut",
                    }
                };
                self.commit_edit(label, None);
            }
            return;
        }
        if m.obj {
            // Esc: the open group is undone and the app state it recorded comes back.
            if let Some(before) = self.tl.cancel_open(&mut self.proj) {
                self.apply_snap(before);
            }
        } else if let Some(p) = m.pre.as_deref() {
            self.edit_op_restore(p);
        } else if let Some(b) = m.back {
            // Extrude + move: the mesh and selection exactly as they were before the extrusion.
            let (mesh, select, mode) = *b;
            self.ed.mesh = mesh;
            self.ed.select = select;
            self.ed.mode = mode;
        } else {
            self.ed.mesh.pos = m.cv;
        }
        self.say("Cancelled");
    }

    // ── sculpt ──
    /// The mouse moved during a sculpt stroke. Grab brushes follow the mouse (one move by the mouse's own step);
    /// every other brush dabs at an even spacing along the path from its last dab (`brush_stroke::StrokeSpacer`),
    /// so a stroke's strength depends on the distance drawn, not on how many mouse events or frames arrived, and a
    /// fast stroke is not dotted.
    pub(crate) fn sculpt_move(&mut self, area: R4, p: [f32; 2], dl: [f32; 2]) {
        use forge_geometry::brush_stroke::{MAX_DABS_PER_MOVE, SPACING, StrokeSpacer};
        if matches!(self.brush, 2 | 6) {
            return self.sculpt_at(area, p, dl);
        }
        let rad = self.gv("brush_size", 100.0).max(4.0);
        let dabs = self.stroke.get_or_insert_with(|| StrokeSpacer::new(p)).advance(p, rad * SPACING, MAX_DABS_PER_MOVE);
        for d in dabs {
            self.sculpt_at(area, d, [0.0, 0.0]);
        }
    }

    pub(crate) fn sculpt_at(&mut self, area: R4, pt: [f32; 2], dl: [f32; 2]) {
        use forge_geometry::brush_stroke::FrontDepth;
        // At a Multiresolution level a Draw / Clay stroke goes into the height tiles, not the cage points.
        if self.multires_stroke(area, pt) {
            return;
        }
        let pr = self.proj(area);
        let rad = self.gv("brush_size", 100.0).max(4.0);
        let k = (self.gv("brush_str", 0.5) * 4.0 * 0.03).min(0.4);
        let sg = if self.gv("dir", 0.0) > 0.5 { -1.0_f32 } else { 1.0 };
        // Both passes below are O(points) and every point is independent, so above `PAR_MIN` they run on several
        // threads (a 1M point stamp was ~7.5 ms on one core, so 50M would be ~400 ms per stamp).
        const PAR_MIN: usize = 100_000;
        // The centroid is summed in fixed blocks (f64) and the blocks added in order, so the result does not
        // depend on how many threads ran.
        const BLOCK: usize = 1 << 16;
        let mut pos = std::mem::take(&mut self.ed.mesh.pos);
        let n = pos.len();
        let threads = if n < PAR_MIN { 1 } else { std::thread::available_parallelism().map_or(1, |t| t.get()).min(16) };
        // The xform is needed by the first pass now too: it also projects every point to find the depth of the surface
        // under the brush (`FrontDepth`), so the far side of the mesh, which projects into the same circle, is left alone.
        let xf = self.slot_xf(self.mesh_slot);
        let xfr = &xf;
        // One pass over every point: the centroid, the depth of the surface under the brush (`FrontDepth`), and the points
        // that project inside the circle (index, screen distance, view depth). The stamp below then only visits those, so
        // its cost follows the brush, not the mesh (#229; before, it projected every point a second time).
        let block_sum = |base: usize, c: &[V3]| {
            let mut s = [0.0_f64; 3];
            let mut fd = FrontDepth::default();
            let mut hits: Vec<(u32, f32, f32)> = Vec::new();
            for (i, v) in c.iter().enumerate() {
                s[0] += v[0] as f64;
                s[1] += v[1] as f64;
                s[2] += v[2] as f64;
                let q = pr.q(xfr.apply(*v));
                if pr.ok(q) {
                    let sp = pr.s(q);
                    let dd = (sp[0] - pt[0]).hypot(sp[1] - pt[1]);
                    fd.add(dd, rad, q[2]);
                    if dd <= rad {
                        hits.push(((base + i) as u32, dd, q[2]));
                    }
                }
            }
            (s, fd, hits)
        };
        type Block = ([f64; 3], FrontDepth, Vec<(u32, f32, f32)>);
        let mut sums: Vec<Block> = (0..n.div_ceil(BLOCK)).map(|_| ([0.0; 3], FrontDepth::default(), Vec::new())).collect();
        if threads == 1 {
            for (bi, (s, c)) in sums.iter_mut().zip(pos.chunks(BLOCK)).enumerate() {
                *s = block_sum(bi * BLOCK, c);
            }
        } else {
            let per = sums.len().div_ceil(threads);
            let bs = &block_sum;
            std::thread::scope(|sc| {
                for (ti, (ss, cs)) in sums.chunks_mut(per).zip(pos.chunks(per * BLOCK)).enumerate() {
                    sc.spawn(move || {
                        for (bi, (s, c)) in ss.iter_mut().zip(cs.chunks(BLOCK)).enumerate() {
                            *s = bs((ti * per + bi) * BLOCK, c);
                        }
                    });
                }
            });
        }
        // Blocks are in point order, so the hits are sorted by index.
        let hits: Vec<(u32, f32, f32)> = sums.iter_mut().flat_map(|b| std::mem::take(&mut b.2)).collect();
        let (tot, front) = sums.iter().fold(([0.0_f64; 3], FrontDepth::default()), |(a, f), (s, g, _)| ([a[0] + s[0], a[1] + s[1], a[2] + s[2]], f.merge(*g)));
        // The deepest a point may be and still be brushed: the surface under the centre plus 1.5 brush radii (world).
        let (ortho, dist, fp) = (pr.ortho, pr.dist, pr.fp);
        let cutoff = front.cutoff(|d| rad * (if ortho { dist } else { d.max(0.05) }) / fp);
        let inv = 1.0 / n.max(1) as f64;
        let cen = [(tot[0] * inv) as f32, (tot[1] * inv) as f32, (tot[2] * inv) as f32];
        // Everything that does not change per point is worked out once: the object's pose (it used to be looked up
        // in the document for EVERY point), the grab brushes' rotation and scale. Points are edited in place:
        // each new position depends only on that point's own old one and `cen`.
        let (rot, scl, par) = (self.cube_rot(), self.cube_scl(), self.parent_world(self.mesh_slot));
        let grab = matches!(self.brush, 2 | 6);
        let brush = self.brush;
        // `chunk` holds the points from index `first` on; `hs` the hits that fall in it.
        let stamp = |chunk: &mut [V3], first: usize, hs: &[(u32, f32, f32)]| {
            for &(i, dd, z) in hs {
                let p = &mut chunk[i as usize - first];
                let old = *p;
                if z > cutoff {
                    continue;
                }
                let t = 1.0 - dd / rad;
                let f = t * t * (3.0 - 2.0 * t);
                let o = sub(old, cen);
                let l = dot(o, o).sqrt().max(1e-4);
                let mut new = old;
                match brush {
                    0 | 1 | 8 => {
                        if sg < 0.0 && l < 0.3 {
                            continue;
                        }
                        new = add(old, mul(o, f * k * sg * 1.5 / l));
                    }
                    3 => new = add(old, mul(sub(cen, old), (f * k * 2.0).min(1.0))),
                    2 | 6 if grab => {
                        let depth = (if pr.ortho { pr.dist } else { z }).max(0.05);
                        let kk = depth / pr.fp;
                        let w = [0, 1, 2].map(|n: usize| pr.b.r[n] * dl[0] * kk - pr.b.u[n] * dl[1] * kk);
                        let l0 = rotinv(Transform::world_dir_to_parent(par, Vec3::from(w)).to_array(), rot);
                        let lv = [l0[0] / scl[0], l0[1] / scl[1], l0[2] / scl[2]];
                        new = add(old, mul(lv, f));
                    }
                    _ => {}
                }
                *p = new.map(|x| x.clamp(-4.0, 4.0));
            }
        };
        // A big brush over a dense mesh can still hit many points: split them by point range across threads.
        if hits.len() < PAR_MIN || threads == 1 {
            stamp(&mut pos, 0, &hits);
        } else {
            let per = n.div_ceil(threads);
            let st = &stamp;
            let hr = &hits;
            std::thread::scope(|sc| {
                for (ci, c) in pos.chunks_mut(per).enumerate() {
                    let (lo, hi) = (ci * per, ci * per + c.len());
                    let a = hr.partition_point(|h| (h.0 as usize) < lo);
                    let b = hr.partition_point(|h| (h.0 as usize) < hi);
                    sc.spawn(move || st(c, lo, &hr[a..b]));
                }
            });
        }
        self.ed.mesh.pos = pos;
    }

    // ── gizmo ──
    pub(crate) fn gizmo_center(&self, r: R4) -> [f32; 2] {
        [r[0] + r[2] - 46.0, r[1] + 40.0]
    }

    pub(crate) fn gizmo_axes(&self, r: R4) -> Vec<GAx> {
        let v = &self.view;
        let (y, pi) = if v.cam {
            let (y, p, _) = self.cam_orient();
            (y, p)
        } else {
            (v.yaw, v.pit)
        };
        let b = basis(y, pi);
        let g = self.gizmo_center(r);
        let mut out = vec![];
        for (d, l, col) in [([1., 0., 0.], "X", 0xe8465a), ([0., 1., 0.], "Y", 0x8cc63e), ([0., 0., 1.], "Z", 0x3f8df0)] {
            for sg in [1.0_f32, -1.0] {
                let dd = mul(d, sg);
                out.push(GAx { x: g[0] + 22.0 * dot(dd, b.r), y: g[1] - 22.0 * dot(dd, b.u), r: if sg > 0.0 { 7.0 } else { 5.5 }, d: dd, l, col, pos: sg > 0.0, z: dot(dd, b.f) });
            }
        }
        out.sort_by(|a, b2| b2.z.total_cmp(&a.z));
        out
    }

    pub(crate) fn gizmo_on(&self, a: R4) -> bool {
        self.view.gizmo && a[2] > 150.0 && a[3] > 170.0
    }
}
