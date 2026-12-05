//! Edit-mode selection: vertex, edge and face select modes.
//!
//! A [`Selection`] always holds all three kinds, derived from whatever was picked. This matters in
//! edge and face mode: two opposite faces of a cube touch all eight vertices, yet only those two faces
//! are selected, so the modeling tools must not rebuild the selection from the vertices.

use std::collections::BTreeSet;

use crate::edit_ops::EditMesh;
use crate::region::Region;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectMode {
    #[default]
    Vertex,
    Edge,
    Face,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    /// One flag per vertex.
    pub verts: Vec<bool>,
    /// Selected edges as (low, high) vertex indices.
    pub edges: BTreeSet<(usize, usize)>,
    /// Selected face indices.
    pub faces: BTreeSet<usize>,
}

fn face_edges(f: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    (0..f.len()).map(|k| {
        let (a, b) = (f[k], f[(k + 1) % f.len()]);
        (a.min(b), a.max(b))
    })
}

impl Selection {
    /// Nothing selected, for a mesh with `n` vertices.
    pub fn none(n: usize) -> Self {
        Self { verts: vec![false; n], ..Self::default() }
    }

    /// Vertex mode: an edge or face is selected when all its vertices are.
    pub fn from_verts(m: &EditMesh, verts: Vec<bool>) -> Self {
        let mut verts = verts;
        verts.resize(m.pos.len(), false);
        let edges = m.selected_edges(&verts).into_iter().collect();
        let faces = m.selected_faces(&verts).into_iter().collect();
        Self { verts, edges, faces }
    }

    /// Edge mode: a face is selected when all its edges are. Edges the mesh does not have are dropped.
    pub fn from_edges(m: &EditMesh, picked: &BTreeSet<(usize, usize)>) -> Self {
        let mut s = Self::none(m.pos.len());
        for (i, f) in m.faces.iter().enumerate() {
            for e in face_edges(f) {
                if picked.contains(&e) {
                    s.edges.insert(e);
                    s.verts[e.0] = true;
                    s.verts[e.1] = true;
                }
            }
            if f.len() >= 3 && face_edges(f).all(|e| picked.contains(&e)) {
                s.faces.insert(i);
            }
        }
        for e in &m.loose {
            if picked.contains(e) && e.0 < s.verts.len() && e.1 < s.verts.len() {
                s.edges.insert(*e);
                s.verts[e.0] = true;
                s.verts[e.1] = true;
            }
        }
        s
    }

    /// Face mode: the picked faces with their edges and vertices.
    pub fn from_faces(m: &EditMesh, picked: &BTreeSet<usize>) -> Self {
        let mut s = Self::none(m.pos.len());
        // Edges are gathered, sorted once and the set built from the sorted list. One `BTreeSet::insert` per edge
        // corner was most of the time of Shift+D on a big selection (1M faces: 531 ms).
        let mut faces: Vec<usize> = Vec::with_capacity(picked.len());
        let mut keys: Vec<u64> = Vec::with_capacity(picked.len() * 4);
        let wide = m.pos.len() > u32::MAX as usize;
        let mut edges: Vec<(usize, usize)> = Vec::new();
        for i in picked {
            let Some(f) = m.faces.get(*i).filter(|f| f.len() >= 3) else { continue };
            faces.push(*i);
            if wide {
                edges.extend(face_edges(f));
            } else {
                keys.extend(face_edges(f).map(|(a, b)| ((a as u64) << 32) | b as u64));
            }
            for v in f {
                s.verts[*v] = true;
            }
        }
        // `picked` is ordered, so `faces` is too.
        s.faces = faces.into_iter().collect();
        if wide {
            s.edges = edges.into_iter().collect();
        } else {
            keys.sort_unstable();
            keys.dedup();
            s.edges = keys.into_iter().map(|k| ((k >> 32) as usize, (k & 0xffff_ffff) as usize)).collect();
        }
        s
    }

    /// The selection as seen after switching to `mode`: going up (vertex to edge to face) keeps only
    /// complete edges or faces, going down keeps everything.
    pub fn to_mode(&self, m: &EditMesh, mode: SelectMode) -> Self {
        match mode {
            SelectMode::Vertex => Self::from_verts(m, self.verts.clone()),
            SelectMode::Edge => Self::from_edges(m, &self.edges),
            SelectMode::Face => Self::from_faces(m, &self.faces),
        }
    }

    /// Adds or removes one vertex, edge or face, whichever `mode` picks.
    pub fn toggle_vert(&self, m: &EditMesh, v: usize) -> Self {
        let mut verts = self.verts.clone();
        verts.resize(m.pos.len(), false);
        if let Some(b) = verts.get_mut(v) {
            *b = !*b;
        }
        Self::from_verts(m, verts)
    }

    pub fn toggle_edge(&self, m: &EditMesh, a: usize, b: usize) -> Self {
        let mut edges = self.edges.clone();
        let e = (a.min(b), a.max(b));
        if !edges.remove(&e) {
            edges.insert(e);
        }
        Self::from_edges(m, &edges)
    }

    pub fn toggle_face(&self, m: &EditMesh, f: usize) -> Self {
        let mut faces = self.faces.clone();
        if !faces.remove(&f) {
            faces.insert(f);
        }
        Self::from_faces(m, &faces)
    }

    /// Ctrl-click: take one vertex out of the selection (nothing happens if it is not picked).
    pub fn remove_vert(&self, m: &EditMesh, v: usize) -> Self {
        let mut verts = self.verts.clone();
        verts.resize(m.pos.len(), false);
        if let Some(b) = verts.get_mut(v) {
            *b = false;
        }
        Self::from_verts(m, verts)
    }

    /// Ctrl-click: take one edge out of the selection.
    pub fn remove_edge(&self, m: &EditMesh, a: usize, b: usize) -> Self {
        let mut edges = self.edges.clone();
        edges.remove(&(a.min(b), a.max(b)));
        Self::from_edges(m, &edges)
    }

    /// Ctrl-click: take one face out of the selection.
    pub fn remove_face(&self, m: &EditMesh, f: usize) -> Self {
        let mut faces = self.faces.clone();
        faces.remove(&f);
        Self::from_faces(m, &faces)
    }

    /// Ctrl-box: everything the box would pick in `mode` is taken out of the current selection; the rest
    /// stays picked.
    pub fn box_subtract(&self, m: &EditMesh, project: impl Fn(usize) -> Option<[f32; 2]>, min: [f32; 2], max: [f32; 2], mode: SelectMode) -> Self {
        self.region_subtract(m, project, &Region::rect(min, max), mode)
    }

    /// The same for any `Region`: what it would pick in `mode` is taken out, the rest stays picked.
    pub fn region_subtract(&self, m: &EditMesh, project: impl Fn(usize) -> Option<[f32; 2]>, region: &Region, mode: SelectMode) -> Self {
        let hit = self.region_select(m, project, region, mode, false);
        match mode {
            SelectMode::Vertex => {
                let mut verts = self.verts.clone();
                verts.resize(m.pos.len(), false);
                for (v, b) in verts.iter_mut().enumerate() {
                    if hit.verts.get(v).copied().unwrap_or(false) {
                        *b = false;
                    }
                }
                Self::from_verts(m, verts)
            }
            SelectMode::Edge => {
                let edges: BTreeSet<(usize, usize)> = self.edges.difference(&hit.edges).copied().collect();
                Self::from_edges(m, &edges)
            }
            SelectMode::Face => {
                let faces: BTreeSet<usize> = self.faces.difference(&hit.faces).copied().collect();
                Self::from_faces(m, &faces)
            }
        }
    }

    /// Keep only what the region also picks in `mode`; everything else leaves the selection.
    pub fn region_intersect(&self, m: &EditMesh, project: impl Fn(usize) -> Option<[f32; 2]>, region: &Region, mode: SelectMode) -> Self {
        let hit = self.region_select(m, project, region, mode, false);
        match mode {
            SelectMode::Vertex => {
                let verts: Vec<bool> = (0..m.pos.len()).map(|v| self.verts.get(v).copied().unwrap_or(false) && hit.verts.get(v).copied().unwrap_or(false)).collect();
                Self::from_verts(m, verts)
            }
            SelectMode::Edge => Self::from_edges(m, &self.edges.intersection(&hit.edges).copied().collect()),
            SelectMode::Face => Self::from_faces(m, &self.faces.intersection(&hit.faces).copied().collect()),
        }
    }

    pub fn vert_count(&self) -> usize {
        self.verts.iter().filter(|b| **b).count()
    }

    /// Edge-loop select: every picked edge grows into the full loop it belongs to, and the result is
    /// the edge-mode selection of those edges.
    ///
    /// A loop runs straight through every vertex that has exactly four edges and four faces (the
    /// usual quad-mesh vertex): at such a vertex it continues along the one edge that shares no face
    /// with the edge it arrived on. It stops at poles (any other valence), at boundaries, and when it
    /// closes back on its start. Edges the mesh does not have are ignored.
    ///
    /// Loose edges (no face) form wire loops: at a vertex with exactly two edges and no face the loop
    /// continues along the other edge, so a picked loose edge selects its whole chain (or closed ring)
    /// up to a fork, a dead end or a face.
    pub fn edge_loops(&self, m: &EditMesh) -> Self {
        let topo = Topo::new(m);
        let mut out = BTreeSet::new();
        for e in &self.edges {
            if topo.has(*e) {
                topo.loop_through(*e, &mut out);
            }
        }
        Self::from_edges(m, &out)
    }

    /// Smart edge loop (Alt+click): like [`Selection::edge_loops`], but the loop also goes on through irregular
    /// vertices (three, five or more faces: poles, cube corners, the odd vertex where a quad grid is
    /// re-meshed) along the edge that splits the faces round the vertex most evenly and continues most straight
    /// (see `smart_next`). It still stops at borders and at a turn sharper than about 100 degrees.
    pub fn edge_loops_smart(&self, m: &EditMesh) -> Self {
        let topo = Topo::new(m);
        let mut out = BTreeSet::new();
        for e in &self.edges {
            if topo.has(*e) {
                topo.loop_through_smart(*e, &mut out);
            }
        }
        Self::from_edges(m, &out)
    }

    /// Walk the edge rings of the picked edges: from an edge across each quad that holds it to the
    /// quad's opposite edge, and on from there. Returns the ring edges and the quads crossed. Stops at
    /// borders, triangles and n-gons; an edge shared by more than two faces is kept but not crossed
    /// (the walk would have to choose). Closed rings end where they began.
    fn walk_rings(&self, m: &EditMesh) -> (BTreeSet<(usize, usize)>, BTreeSet<usize>) {
        let n = m.pos.len();
        let ok = |f: &Vec<usize>| f.len() == 4 && f.iter().all(|v| *v < n);
        let mut faces_of: std::collections::BTreeMap<(usize, usize), Vec<usize>> = Default::default();
        for (fi, f) in m.faces.iter().enumerate().filter(|(_, f)| ok(f)) {
            for e in face_edges(f) {
                faces_of.entry(e).or_default().push(fi);
            }
        }
        let (mut edges, mut crossed) = (BTreeSet::new(), BTreeSet::new());
        let mut todo: Vec<(usize, usize)> = self.edges.iter().copied().filter(|e| faces_of.contains_key(e)).collect();
        while let Some(e) = todo.pop() {
            if !edges.insert(e) {
                continue;
            }
            let fs = &faces_of[&e];
            if fs.len() > 2 {
                continue;
            }
            for &fi in fs {
                let f = &m.faces[fi];
                let Some(k) = (0..4).find(|k| {
                    let (a, b) = (f[*k], f[(*k + 1) % 4]);
                    (a.min(b), a.max(b)) == e
                }) else {
                    continue;
                };
                let (c, d) = (f[(k + 2) % 4], f[(k + 3) % 4]);
                let opposite = (c.min(d), c.max(d));
                crossed.insert(fi);
                if !edges.contains(&opposite) {
                    todo.push(opposite);
                }
            }
        }
        (edges, crossed)
    }

    /// Edge rings (Blender's Ctrl Alt-click ring select): the picked edges grown into the edges that
    /// lie across the quads from them, all the way along. Result is edge mode. On a cube an edge's
    /// ring is its four parallel edges.
    pub fn edge_rings(&self, m: &EditMesh) -> Self {
        let (edges, _) = self.walk_rings(m);
        Self::from_edges(m, &edges)
    }

    /// Face loops: the quads a ring of the picked edges passes through (the strip of faces between
    /// the ring edges). Result is face mode. On a cube an edge gives the four faces around it.
    pub fn face_loops(&self, m: &EditMesh) -> Self {
        let (_, faces) = self.walk_rings(m);
        Self::from_faces(m, &faces)
    }

    /// Face loops from picked FACES (Blender's Ctrl Alt-click on a face edge, here from a selection):
    /// every pair of selected quads that share an edge gives a direction (across that edge), and the
    /// strip of quads is walked both ways from the pair, entering each quad by one edge and leaving by
    /// the opposite one. It stops at borders, triangles, n-gons and edges with more than two faces,
    /// and ends where it began when the strip closes. Selected faces with no selected neighbour have
    /// no direction and stay as they are, as does everything already selected. Result is face mode.
    /// On a cube two adjacent faces give the four faces around them; on a grid, the row or column.
    pub fn face_loops_from_faces(&self, m: &EditMesh) -> Self {
        let n = m.pos.len();
        let quad = |fi: usize| m.faces.get(fi).is_some_and(|f| f.len() == 4 && f.iter().all(|v| *v < n));
        let mut faces_of: std::collections::BTreeMap<(usize, usize), Vec<usize>> = Default::default();
        for (fi, f) in m.faces.iter().enumerate() {
            if f.len() >= 3 && f.iter().all(|v| *v < n) {
                for e in face_edges(f) {
                    faces_of.entry(e).or_default().push(fi);
                }
            }
        }
        // The quad beyond `f` when leaving it across `edge`, and the edge it is left by next.
        let step = |f: usize, edge: (usize, usize)| -> Option<(usize, (usize, usize))> {
            let fs = faces_of.get(&edge)?;
            if fs.len() != 2 {
                return None;
            }
            let g = if fs[0] == f { fs[1] } else { fs[0] };
            if g == f || !quad(g) {
                return None;
            }
            let q = &m.faces[g];
            let k = (0..4).find(|k| {
                let (a, b) = (q[*k], q[(*k + 1) % 4]);
                (a.min(b), a.max(b)) == edge
            })?;
            let (c, d) = (q[(k + 2) % 4], q[(k + 3) % 4]);
            Some((g, (c.min(d), c.max(d))))
        };
        // The edge of quad `f` opposite to `edge`.
        let opposite = |f: usize, edge: (usize, usize)| -> Option<(usize, usize)> {
            let q = &m.faces[f];
            let k = (0..4).find(|k| {
                let (a, b) = (q[*k], q[(*k + 1) % 4]);
                (a.min(b), a.max(b)) == edge
            })?;
            let (c, d) = (q[(k + 2) % 4], q[(k + 3) % 4]);
            Some((c.min(d), c.max(d)))
        };
        let mut out: BTreeSet<usize> = self.faces.clone();
        for (&edge, fs) in &faces_of {
            if fs.len() != 2 || !fs.iter().all(|f| self.faces.contains(f) && quad(*f)) {
                continue;
            }
            // Walk from each of the two faces away from the other one.
            for from in [fs[0], fs[1]] {
                // `from` is left by the edge opposite to the one it shares with the other face.
                let Some(mut leave) = opposite(from, edge) else { continue };
                let mut f = from;
                for _ in 0..=m.faces.len() {
                    let Some((g, next)) = step(f, leave) else { break };
                    if g == from {
                        break; // closed strip
                    }
                    out.insert(g);
                    f = g;
                    leave = next;
                }
            }
        }
        Self::from_faces(m, &out)
    }

    /// Box select. `project(v)` is the screen position of vertex `v` (`None` when it cannot be shown:
    /// behind the camera, or hidden if the caller does occlusion), `min` / `max` the rectangle's
    /// corners (in any order). What is picked depends on `mode`: vertices inside; edges with any part
    /// inside (the segment touches the rectangle); faces that overlap the rectangle at all (all their
    /// corners must project). With `extend` the result is added to this selection, otherwise it
    /// replaces it. NaN corners or positions are never inside.
    pub fn box_select(&self, m: &EditMesh, project: impl Fn(usize) -> Option<[f32; 2]>, min: [f32; 2], max: [f32; 2], mode: SelectMode, extend: bool) -> Self {
        self.region_select(m, project, &Region::rect(min, max), mode, extend)
    }

    /// The same for any `Region` (Select Box, Select Circle, Select Lasso): vertices inside; edges with
    /// any part inside; faces by `Region::picks_face` (a box takes a face it overlaps, a circle or lasso
    /// the faces whose middle is inside). A region that cannot hold anything (NaN, empty lasso, no
    /// radius) picks nothing: with `extend` the selection stays as it was, otherwise it is emptied.
    pub fn region_select(&self, m: &EditMesh, project: impl Fn(usize) -> Option<[f32; 2]>, region: &Region, mode: SelectMode, extend: bool) -> Self {
        let n = m.pos.len();
        if !region.is_valid() {
            return if extend { self.clone() } else { Self::none(n) };
        }
        let screen: Vec<Option<[f32; 2]>> = (0..n).map(|v| project(v).filter(|p| p[0].is_finite() && p[1].is_finite())).collect();
        let vin = |v: usize| screen.get(v).copied().flatten().is_some_and(|p| region.contains(p));
        // Blender's solid-mode box: an edge counts when any part of it is inside the region, not only when both ends are.
        let edge_touches = |e: (usize, usize)| match (screen.get(e.0).copied().flatten(), screen.get(e.1).copied().flatten()) {
            (Some(a), Some(b)) => region.hits_segment(a, b),
            _ => false,
        };
        let valid = |f: &Vec<usize>| f.len() >= 3 && f.iter().all(|v| *v < n);
        match mode {
            SelectMode::Vertex => {
                let mut verts: Vec<bool> = (0..n).map(|v| vin(v)).collect();
                if extend {
                    for v in 0..n {
                        verts[v] |= self.verts.get(v).copied().unwrap_or(false);
                    }
                }
                Self::from_verts(m, verts)
            }
            SelectMode::Edge => {
                let mut picked: BTreeSet<(usize, usize)> = if extend { self.edges.clone() } else { BTreeSet::new() };
                for f in m.faces.iter().filter(|f| valid(f)) {
                    for e in face_edges(f) {
                        if edge_touches(e) {
                            picked.insert(e);
                        }
                    }
                }
                for e in &m.loose {
                    if edge_touches(*e) {
                        picked.insert(*e);
                    }
                }
                Self::from_edges(m, &picked)
            }
            SelectMode::Face => {
                let mut picked: BTreeSet<usize> = if extend { self.faces.clone() } else { BTreeSet::new() };
                for (i, f) in m.faces.iter().enumerate().filter(|(_, f)| valid(f)) {
                    let pts: Option<Vec<[f32; 2]>> = f.iter().map(|v| screen[*v]).collect();
                    if pts.is_some_and(|pts| region.picks_face(&pts)) {
                        picked.insert(i);
                    }
                }
                Self::from_faces(m, &picked)
            }
        }
    }

    /// Vertex neighbours through face edges and loose edges (each pair once is enough here).
    fn neighbour_pairs(m: &EditMesh) -> Vec<(usize, usize)> {
        let n = m.pos.len();
        let mut out = Vec::new();
        for f in m.faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) {
            for k in 0..f.len() {
                out.push((f[k], f[(k + 1) % f.len()]));
            }
        }
        out.extend(m.loose.iter().copied().filter(|(a, b)| *a < n && *b < n));
        out
    }

    /// Select more: every vertex that shares an edge with a selected vertex joins (Blender's
    /// Ctrl Numpad+). Worked out on vertices, so in edge / face mode the result is the complete
    /// edges / faces that grown vertex set contains. Loose edges count as edges; a lone point grows nothing.
    pub fn select_more(&self, m: &EditMesh) -> Self {
        let n = m.pos.len();
        let mut verts: Vec<bool> = (0..n).map(|v| self.verts.get(v).copied().unwrap_or(false)).collect();
        for (a, b) in Self::neighbour_pairs(m) {
            if self.verts.get(a).copied().unwrap_or(false) {
                verts[b] = true;
            }
            if self.verts.get(b).copied().unwrap_or(false) {
                verts[a] = true;
            }
        }
        Self::from_verts(m, verts)
    }

    /// Select less (Ctrl Numpad-): a selected vertex stays only if every vertex it shares an edge
    /// with is selected too, so the selection loses its outer ring. The exact inverse of
    /// `select_more` only for selections that were grown by it. Loose edges count as edges; a lone
    /// point has no edge to lose and stays.
    pub fn select_less(&self, m: &EditMesh) -> Self {
        let n = m.pos.len();
        let mut verts: Vec<bool> = (0..n).map(|v| self.verts.get(v).copied().unwrap_or(false)).collect();
        for (a, b) in Self::neighbour_pairs(m) {
            let (sa, sb) = (self.verts.get(a).copied().unwrap_or(false), self.verts.get(b).copied().unwrap_or(false));
            if sa && !sb {
                verts[a] = false;
            }
            if sb && !sa {
                verts[b] = false;
            }
        }
        Self::from_verts(m, verts)
    }

    /// Select linked: everything connected, through shared vertices, to anything selected. Faces
    /// that only touch at a corner are connected (that is what one object piece is). The result is
    /// the whole pieces in vertex mode terms, so it is the same in edge and face mode.
    pub fn select_linked(&self, m: &EditMesh) -> Self {
        let n = m.pos.len();
        // Union-find over the vertices of every face.
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for f in m.faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) {
            for w in f.windows(2) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                parent[a] = b;
            }
        }
        for (a, b) in m.loose.iter().filter(|(a, b)| *a < n && *b < n) {
            let (ra, rb) = (find(&mut parent, *a), find(&mut parent, *b));
            parent[ra] = rb;
        }
        let mut hot = vec![false; n];
        for v in 0..n {
            if self.verts.get(v).copied().unwrap_or(false) {
                let r = find(&mut parent, v);
                hot[r] = true;
            }
        }
        // Only vertices that belong to a face are pulled in; a loose vertex is linked to nothing.
        let mut used = vec![false; n];
        for f in m.faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) {
            for v in f {
                used[*v] = true;
            }
        }
        for (a, b) in m.loose.iter().filter(|(a, b)| *a < n && *b < n) {
            used[*a] = true;
            used[*b] = true;
        }
        let verts: Vec<bool> = (0..n)
            .map(|v| self.verts.get(v).copied().unwrap_or(false) || (used[v] && hot[find(&mut parent, v)]))
            .collect();
        Self::from_verts(m, verts)
    }
}

/// Edge and face adjacency of an [`EditMesh`], for walking loops.
struct Topo<'a> {
    m: &'a EditMesh,
    /// Edges at each vertex.
    at: Vec<BTreeSet<(usize, usize)>>,
    /// Faces at each vertex (counted once per corner).
    faces_at: Vec<usize>,
    /// The faces (indices) at each vertex, for walking round it.
    vfaces: Vec<Vec<usize>>,
}

impl<'a> Topo<'a> {
    fn new(m: &'a EditMesh) -> Self {
        let n = m.pos.len();
        let mut at = vec![BTreeSet::new(); n];
        let mut faces_at = vec![0; n];
        let mut vfaces = vec![vec![]; n];
        for (fi, f) in m.faces.iter().enumerate().filter(|(_, f)| f.len() >= 3 && f.iter().all(|v| *v < n)) {
            for e in face_edges(f) {
                at[e.0].insert(e);
                at[e.1].insert(e);
            }
            for v in f {
                faces_at[*v] += 1;
                vfaces[*v].push(fi);
            }
        }
        for e in m.loose.iter().filter(|(a, b)| *a < n && *b < n && a != b) {
            at[e.0].insert(*e);
            at[e.1].insert(*e);
        }
        Self { m, at, faces_at, vfaces }
    }

    fn has(&self, e: (usize, usize)) -> bool {
        self.at.get(e.0).is_some_and(|s| s.contains(&e))
    }

    /// The edge a loop continues along when it arrives at `v` on `e`.
    fn next(&self, e: (usize, usize), v: usize) -> Option<(usize, usize)> {
        // Wire vertex: two edges, no face (a point in a chain of loose edges).
        if self.faces_at[v] == 0 && self.at[v].len() == 2 {
            return self.at[v].iter().find(|x| **x != e).copied();
        }
        if self.at[v].len() != 4 || self.faces_at[v] != 4 {
            return None;
        }
        // Edges that share a face with `e` at `v`: the neighbours of `v` in each face holding `e`.
        let mut beside = BTreeSet::new();
        for f in self.m.faces.iter().filter(|f| f.len() >= 3) {
            if face_edges(f).any(|x| x == e) {
                if let Some(k) = f.iter().position(|x| *x == v) {
                    for w in [f[(k + f.len() - 1) % f.len()], f[(k + 1) % f.len()]] {
                        beside.insert((v.min(w), v.max(w)));
                    }
                }
            }
        }
        let mut free = self.at[v].iter().filter(|x| **x != e && !beside.contains(*x));
        match (free.next(), free.next()) {
            (Some(x), None) => Some(*x),
            _ => None,
        }
    }

    /// The neighbours of `v` in order round it, when its faces form ONE closed fan (an inside vertex of a
    /// manifold mesh). `None` at a border, at a fork of faces, or when the faces do not close up.
    fn ring(&self, v: usize) -> Option<Vec<usize>> {
        let fs = &self.vfaces[v];
        if fs.len() < 3 {
            return None;
        }
        let mut pairs: Vec<(usize, usize)> = vec![];
        for &fi in fs {
            let f = &self.m.faces[fi];
            let k = f.iter().position(|x| *x == v)?;
            pairs.push((f[(k + f.len() - 1) % f.len()], f[(k + 1) % f.len()]));
        }
        let mut used = vec![false; pairs.len()];
        used[0] = true;
        let mut ring = vec![pairs[0].0];
        let mut cur = pairs[0].1;
        while cur != ring[0] {
            if ring.len() > pairs.len() {
                return None;
            }
            ring.push(cur);
            let k = (0..pairs.len()).find(|k| !used[*k] && (pairs[*k].0 == cur || pairs[*k].1 == cur))?;
            used[k] = true;
            cur = if pairs[k].0 == cur { pairs[k].1 } else { pairs[k].0 };
        }
        (ring.len() == pairs.len() && used.iter().all(|u| *u)).then_some(ring)
    }

    /// Like [`Topo::next`], but also goes on through an irregular vertex (three, five, six... faces): of the edges
    /// that split the faces round the vertex most evenly (the opposite one when the count is even, one of the
    /// two middle ones when it is odd) it takes the one that continues most straight, and gives up when even
    /// that one turns sharper than about 100 degrees. When two are equally straight (a pole, a cube corner) and
    /// `look` is set, the one whose own walk goes on longer wins, then the lower edge.
    fn smart_next(&self, e: (usize, usize), v: usize, look: bool) -> Option<(usize, usize)> {
        if let Some(x) = self.next(e, v) {
            return Some(x);
        }
        let ring = self.ring(v)?;
        let n = ring.len();
        let u = if e.0 == v { e.1 } else { e.0 };
        let i = ring.iter().position(|w| *w == u)?;
        let offs: Vec<usize> = if n % 2 == 0 { vec![n / 2] } else { vec![(n - 1) / 2, n.div_ceil(2)] };
        let pv = self.m.pos[v];
        let dir = |w: usize| {
            let d = [self.m.pos[w][0] - pv[0], self.m.pos[w][1] - pv[1], self.m.pos[w][2] - pv[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-12);
            [d[0] / l, d[1] / l, d[2] / l]
        };
        let din = dir(u);
        let mut c: Vec<((usize, usize), f32)> = offs
            .iter()
            .map(|j| {
                let w = ring[(i + j) % n];
                let d = dir(w);
                ((v.min(w), v.max(w)), din[0] * d[0] + din[1] * d[1] + din[2] * d[2])
            })
            .collect();
        c.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        if c[0].1 > -0.2 {
            return None;
        }
        if look && c.len() == 2 && (c[1].1 - c[0].1).abs() < 0.02 {
            let go = |x: (usize, usize)| self.follow(x, if x.0 == v { x.1 } else { x.0 }, 48);
            if go(c[1].0) > go(c[0].0) {
                return Some(c[1].0);
            }
        }
        Some(c[0].0)
    }

    /// How many more edges the smart walk (without looking ahead) goes on after arriving at `v` on `e`.
    fn follow(&self, mut e: (usize, usize), mut v: usize, limit: usize) -> usize {
        let mut n = 0;
        while n < limit {
            let Some(nx) = self.smart_next(e, v, false) else { break };
            n += 1;
            v = if nx.0 == v { nx.1 } else { nx.0 };
            e = nx;
        }
        n
    }

    fn loop_through_smart(&self, start: (usize, usize), out: &mut BTreeSet<(usize, usize)>) {
        out.insert(start);
        for first in [start.1, start.0] {
            let (mut e, mut v) = (start, first);
            for _ in 0..=self.m.faces.len() * 4 + self.m.loose.len() {
                let Some(nx) = self.smart_next(e, v, true) else { break };
                if nx == start || !out.insert(nx) {
                    break;
                }
                v = if nx.0 == v { nx.1 } else { nx.0 };
                e = nx;
            }
        }
    }

    fn loop_through(&self, start: (usize, usize), out: &mut BTreeSet<(usize, usize)>) {
        out.insert(start);
        for first in [start.1, start.0] {
            let (mut e, mut v) = (start, first);
            for _ in 0..=self.m.faces.len() * 4 + self.m.loose.len() {
                let Some(nx) = self.next(e, v) else { break };
                if nx == start {
                    break;
                }
                out.insert(nx);
                v = if nx.0 == v { nx.1 } else { nx.0 };
                e = nx;
            }
        }
    }
}

/// What a modeling operation works on: plain vertex flags, or a [`Selection`] that remembers exactly
/// which edges and faces were picked.
pub trait Picked {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize>;
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)>;
    /// The picked vertices (a vertex that belongs to no face can be picked too).
    fn verts_in(&self, m: &EditMesh) -> Vec<usize>;
}

impl Picked for [bool] {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        m.selected_faces(self)
    }
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)> {
        m.selected_edges(self)
    }
    fn verts_in(&self, m: &EditMesh) -> Vec<usize> {
        (0..m.pos.len().min(self.len())).filter(|v| self[*v]).collect()
    }
}

impl Picked for Vec<bool> {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        m.selected_faces(self)
    }
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)> {
        m.selected_edges(self)
    }
    fn verts_in(&self, m: &EditMesh) -> Vec<usize> {
        self.as_slice().verts_in(m)
    }
}

impl Picked for Selection {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        self.faces.iter().copied().filter(|i| *i < m.faces.len()).collect()
    }
    fn edges_in(&self, _: &EditMesh) -> Vec<(usize, usize)> {
        self.edges.iter().copied().collect()
    }
    fn verts_in(&self, m: &EditMesh) -> Vec<usize> {
        self.verts.as_slice().verts_in(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `from_faces` builds its sets from sorted lists; they must be what one-by-one inserts give.
    #[test]
    fn from_faces_matches_inserting_one_by_one() {
        let (pos, faces) = crate::bench_scene::cube_sphere(7);
        let m = EditMesh { pos, faces, ..Default::default() };
        // Every third face, plus an out-of-range index and a face with fewer than 3 corners listed (both ignored).
        let picked: BTreeSet<usize> = (0..m.faces.len()).step_by(3).chain([m.faces.len() + 5]).collect();
        let got = Selection::from_faces(&m, &picked);
        let mut want = Selection::none(m.pos.len());
        for i in &picked {
            let Some(f) = m.faces.get(*i).filter(|f| f.len() >= 3) else { continue };
            want.faces.insert(*i);
            want.edges.extend(face_edges(f));
            for v in f {
                want.verts[*v] = true;
            }
        }
        assert_eq!(got, want);
    }

    /// Faces: 0 bottom, 1 top, 2 front, 3 back, 4 right, 5 left.
    fn cube() -> EditMesh {
        let pos = vec![
            [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
            [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
        ];
        let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
        EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect())
    }

    fn counts(s: &Selection) -> (usize, usize, usize) {
        (s.vert_count(), s.edges.len(), s.faces.len())
    }

    #[test]
    fn opposite_faces_stay_two_faces() {
        let m = cube();
        let s = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 1);
        assert_eq!(counts(&s), (8, 8, 2));
        assert_eq!(counts(&s.to_mode(&m, SelectMode::Face)), (8, 8, 2));
        // Going down to vertex mode keeps the vertices, which then cover the whole cube.
        assert_eq!(counts(&s.to_mode(&m, SelectMode::Vertex)), (8, 12, 6));
        assert_eq!(counts(&s.toggle_face(&m, 0)), (4, 4, 1));
    }

    #[test]
    fn two_opposite_edges_are_not_a_face() {
        let m = cube();
        let s = Selection::none(8).toggle_edge(&m, 5, 4).toggle_edge(&m, 6, 7);
        assert_eq!(counts(&s), (4, 2, 0));
        let all = s.toggle_edge(&m, 5, 6).toggle_edge(&m, 7, 4);
        assert_eq!(counts(&all), (4, 4, 1));
        assert_eq!(counts(&all.toggle_edge(&m, 4, 5)), (4, 3, 0));
    }

    #[test]
    fn switching_up_drops_incomplete_pieces() {
        let m = cube();
        let one = Selection::none(8).toggle_vert(&m, 4);
        assert_eq!(counts(&one.to_mode(&m, SelectMode::Edge)), (0, 0, 0));
        let edge = one.toggle_vert(&m, 5);
        assert_eq!(counts(&edge.to_mode(&m, SelectMode::Edge)), (2, 1, 0));
        assert_eq!(counts(&edge.to_mode(&m, SelectMode::Face)), (0, 0, 0));
    }

    #[test]
    fn unknown_edges_and_faces_are_ignored() {
        let m = cube();
        assert_eq!(counts(&Selection::none(8).toggle_edge(&m, 0, 6)), (0, 0, 0));
        assert_eq!(counts(&Selection::none(8).toggle_face(&m, 99)), (0, 0, 0));
    }

    #[test]
    fn extrude_and_inset_work_on_the_picked_faces_only() {
        for inset in [false, true] {
            let mut m = cube();
            let s = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 1);
            let new = if inset { m.inset(&s, 0.3) } else { m.extrude(&s) }.unwrap();
            // Two faces, each gaining 4 vertices and a ring of 4 quads. (As vertex flags this
            // selection would have meant all six faces.)
            assert_eq!((m.pos.len(), m.faces.len(), new.len()), (16, 14, 8));
            // The picked faces keep their indices, so they can stay selected.
            let after = Selection::from_faces(&m, &s.faces);
            assert_eq!(counts(&after), (8, 8, 2));
            assert!(after.verts.iter().enumerate().all(|(v, on)| *on == new.contains(&v)));
        }
    }

    #[test]
    fn bevel_takes_only_the_picked_edges() {
        let mut picked = cube();
        let s = Selection::none(8).toggle_edge(&picked, 4, 5).toggle_edge(&picked, 6, 7);
        picked.bevel(&s, 0.2).unwrap();
        // One strip per picked edge; the same four vertices as flags would bevel the whole top outline.
        assert_eq!(picked.faces.len(), 8);
        let mut flagged = cube();
        flagged.bevel(&s.verts, 0.2).unwrap();
        assert!(flagged.faces.len() > picked.faces.len());
    }

    /// A flat grid of 3x3 quads (4x4 vertices), vertex (x, y) = y * 4 + x.
    fn grid() -> EditMesh {
        let pos = (0..16).map(|i| [(i % 4) as f32, (i / 4) as f32, 0.]).collect();
        let mut faces = Vec::new();
        for y in 0..3 {
            for x in 0..3 {
                let i = y * 4 + x;
                faces.push(vec![i, i + 1, i + 5, i + 4]);
            }
        }
        EditMesh::new(pos, faces)
    }

    #[test]
    fn a_cube_edge_cannot_grow_because_its_vertices_are_poles() {
        let m = cube();
        // Every cube vertex has three edges, so a loop stops at once: the edge stays one edge.
        let s = Selection::none(8).toggle_edge(&m, 0, 4).edge_loops(&m);
        assert_eq!(counts(&s), (2, 1, 0));
    }

    #[test]
    fn loops_on_a_grid_run_straight_and_stop_at_the_border() {
        let m = grid();
        // The inner horizontal edge (1,1)-(2,1) runs through interior vertices 5 and 6, then hits the
        // border, which has three edges and two faces: the loop is the whole row y = 1, edge by edge.
        let s = Selection::none(16).toggle_edge(&m, 5, 6).edge_loops(&m);
        assert_eq!(s.edges.iter().copied().collect::<Vec<_>>(), vec![(4, 5), (5, 6), (6, 7)]);
        // An edge on the border is a loop of its own (border vertices are not four-valent interior).
        let b = Selection::none(16).toggle_edge(&m, 0, 1).edge_loops(&m);
        assert_eq!(counts(&b), (2, 1, 0));
    }

    #[test]
    fn a_closed_loop_ends_where_it_began() {
        // A ring of 4 quads round a cylinder-like band (two stacked squares), four-valent in the ring.
        let pos = vec![
            [-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.],
            [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
            [-1., -1., 2.], [1., -1., 2.], [1., 1., 2.], [-1., 1., 2.],
        ];
        let mut faces = Vec::new();
        for z in 0..2 {
            for k in 0..4 {
                let (a, b) = (z * 4 + k, z * 4 + (k + 1) % 4);
                faces.push(vec![a, b, b + 4, a + 4]);
            }
        }
        let m = EditMesh::new(pos, faces);
        // The middle ring (vertices 4..8) is a closed loop.
        let s = Selection::none(12).toggle_edge(&m, 4, 5).edge_loops(&m);
        assert_eq!(s.edges.iter().copied().collect::<Vec<_>>(), vec![(4, 5), (4, 7), (5, 6), (6, 7)]);
    }

    #[test]
    fn loops_ignore_unknown_edges_and_leave_nothing_selected_alone() {
        let m = grid();
        assert_eq!(counts(&Selection::none(16).edge_loops(&m)), (0, 0, 0));
        let mut s = Selection::none(16);
        s.edges.insert((0, 15));
        assert_eq!(counts(&s.edge_loops(&m)), (0, 0, 0));
    }

    #[test]
    fn select_linked_takes_the_whole_piece_only() {
        // Two cubes side by side in one mesh, 16 vertices.
        let c = cube();
        let mut pos = c.pos.clone();
        pos.extend(c.pos.iter().map(|p| [p[0] + 5., p[1], p[2]]));
        let mut faces = c.faces.clone();
        faces.extend(c.faces.iter().map(|f| f.iter().map(|v| v + 8).collect()));
        let m = EditMesh::new(pos, faces);
        let one = Selection::none(16).toggle_vert(&m, 2);
        let linked = one.select_linked(&m);
        assert_eq!(counts(&linked), (8, 12, 6));
        assert!(linked.verts[..8].iter().all(|b| *b) && linked.verts[8..].iter().all(|b| !*b));
        // Selecting in both pieces takes both; selecting nothing takes nothing.
        let both = one.toggle_vert(&m, 9).select_linked(&m);
        assert_eq!(counts(&both), (16, 24, 12));
        assert_eq!(counts(&Selection::none(16).select_linked(&m)), (0, 0, 0));
    }

    #[test]
    fn select_linked_ignores_loose_vertices() {
        let mut m = cube();
        m.pos.push([9., 9., 9.]);
        let s = Selection::none(9).toggle_vert(&m, 8).select_linked(&m);
        assert_eq!(counts(&s), (1, 0, 0));
        let c = Selection::none(9).toggle_vert(&m, 0).select_linked(&m);
        assert_eq!(counts(&c), (8, 12, 6));
    }

    #[test]
    fn select_more_grows_one_ring_and_less_takes_it_back() {
        let m = grid();
        let n = m.pos.len();
        // Find the grid's vertex count per side from the mesh itself.
        let centre = (0..n).max_by_key(|v| m.faces.iter().filter(|f| f.contains(v)).count()).unwrap();
        let one = Selection::none(n).toggle_vert(&m, centre);
        let more = one.select_more(&m);
        let ring = (0..n).filter(|v| more.verts[*v]).count();
        assert!(ring > 1 && ring <= 9, "centre plus its neighbours: {ring}");
        assert!(more.verts[centre]);
        let again = more.select_more(&m);
        assert!((0..n).filter(|v| again.verts[*v]).count() > ring, "grows again");
        assert_eq!(more.select_less(&m).verts, one.verts, "less undoes a grow on an interior vertex");
        assert_eq!(one.select_less(&m).verts.iter().filter(|b| **b).count(), 0, "a lone vertex has an unselected neighbour");
    }

    #[test]
    fn select_more_on_a_cube_takes_the_three_neighbours_and_everything_after_that() {
        let m = cube();
        let one = Selection::none(8).toggle_vert(&m, 0);
        let more = one.select_more(&m);
        assert_eq!(more.verts.iter().filter(|b| **b).count(), 4, "itself and three edge neighbours");
        assert_eq!(more.select_more(&m).verts.iter().filter(|b| **b).count(), 7, "all but the far corner");
        assert_eq!(more.select_more(&m).select_more(&m).verts.iter().filter(|b| **b).count(), 8);
        let all = Selection::none(8).toggle_vert(&m, 0).select_linked(&m);
        assert_eq!(all.select_less(&m).verts.iter().filter(|b| **b).count(), 8, "a closed whole has no outer ring");
    }

    #[test]
    fn select_more_and_less_leave_empty_and_loose_alone() {
        let mut m = cube();
        m.pos.push([9., 9., 9.]);
        assert_eq!(counts(&Selection::none(9).select_more(&m)), (0, 0, 0));
        assert_eq!(counts(&Selection::none(9).select_less(&m)), (0, 0, 0));
        let loose = Selection::none(9).toggle_vert(&m, 8);
        assert_eq!(counts(&loose.select_more(&m)), (1, 0, 0));
        assert_eq!(counts(&loose.select_less(&m)), (1, 0, 0));
    }

    #[test]
    fn a_cube_edge_ring_is_its_four_parallel_edges_and_the_face_loop_is_four_faces() {
        let m = cube();
        let e = *m.faces[0].iter().zip(m.faces[0].iter().cycle().skip(1)).map(|(a, b)| (*a.min(b), *a.max(b))).collect::<Vec<_>>().first().unwrap();
        let one = Selection::none(8).toggle_edge(&m, e.0, e.1);
        let ring = one.edge_rings(&m);
        assert_eq!(ring.edges.len(), 4, "{:?}", ring.edges);
        assert!(ring.edges.contains(&e));
        // They are parallel: the same axis changes along each.
        let axis = |(a, b): (usize, usize)| (0..3).find(|k| m.pos[a][*k] != m.pos[b][*k]).unwrap();
        assert!(ring.edges.iter().all(|x| axis(*x) == axis(e)));
        let fl = one.face_loops(&m);
        assert_eq!(fl.faces.len(), 4);
    }

    #[test]
    fn rings_on_a_grid_run_across_and_stop_at_the_border() {
        let m = grid();
        // The horizontal edge (4, 5) sits between face rows 0 and 1; its ring goes up through them.
        let one = Selection::none(16).toggle_edge(&m, 4, 5);
        let ring = one.edge_rings(&m);
        assert_eq!(ring.edges, [(0, 1), (4, 5), (8, 9), (12, 13)].into_iter().collect(), "straight up, ends at the border");
        assert_eq!(one.face_loops(&m).faces.len(), 3, "three faces in the column");
        // A border edge has one quad: its ring still crosses it and runs on.
        let border = Selection::none(16).toggle_edge(&m, 0, 1).edge_rings(&m);
        assert_eq!(border.edges.len(), 4);
    }

    #[test]
    fn rings_ignore_triangles_unknown_edges_and_empty_selections() {
        let m = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], vec![vec![0, 1, 2]]);
        let t = Selection::none(3).toggle_edge(&m, 0, 1);
        assert_eq!(counts(&t.edge_rings(&m)), (0, 0, 0), "a triangle has no opposite edge: nothing crossed");
        assert_eq!(counts(&Selection::none(16).edge_rings(&grid())), (0, 0, 0));
        assert_eq!(counts(&Selection::none(16).face_loops(&grid())), (0, 0, 0));
    }

    /// A top-down view of the grid: screen = (x, y).
    fn top(m: &EditMesh) -> impl Fn(usize) -> Option<[f32; 2]> + '_ {
        move |v| Some([m.pos[v][0], m.pos[v][1]])
    }

    #[test]
    fn box_select_picks_vertices_edges_and_faces_by_mode() {
        let m = grid();
        let none = Selection::none(16);
        // Covers x 0..=1, y 0..=1: vertices 0, 1, 4, 5 = one face.
        let v = none.box_select(&m, top(&m), [-0.1, -0.1], [1.1, 1.1], SelectMode::Vertex, false);
        assert_eq!(counts(&v), (4, 4, 1));
        // Edges count when any part of them is in the box: a thin box across the middle of edge 0-1 picks it
        // although neither end is inside, and nothing else.
        let e = none.box_select(&m, top(&m), [0.4, -0.1], [0.6, 0.1], SelectMode::Edge, false);
        assert_eq!(e.edges.iter().copied().collect::<Vec<_>>(), vec![(0, 1)]);
        // Likewise a small box on a grid corner touches all four faces around it, though no centre is inside.
        let c = none.box_select(&m, top(&m), [0.9, 0.9], [1.1, 1.1], SelectMode::Face, false);
        assert_eq!(c.faces.len(), 4);
        // Face mode takes faces by centre: a box around only the centre (0.5, 0.5) picks that face.
        let f = none.box_select(&m, top(&m), [0.4, 0.4], [0.6, 0.6], SelectMode::Face, false);
        assert_eq!(f.faces.iter().copied().collect::<Vec<_>>(), vec![0]);
        assert_eq!(f.vert_count(), 4, "its corners come with it");
        // In vertex mode that same small box catches no vertex.
        assert_eq!(none.box_select(&m, top(&m), [0.4, 0.4], [0.6, 0.6], SelectMode::Vertex, false).vert_count(), 0);
    }

    #[test]
    fn box_corners_may_come_in_any_order_and_extend_adds_instead_of_replacing() {
        let m = grid();
        let none = Selection::none(16);
        let a = none.box_select(&m, top(&m), [1.1, 1.1], [-0.1, -0.1], SelectMode::Vertex, false);
        assert_eq!(a.vert_count(), 4);
        let b = a.box_select(&m, top(&m), [1.9, 1.9], [3.1, 3.1], SelectMode::Vertex, true);
        assert_eq!(b.vert_count(), 8);
        let c = a.box_select(&m, top(&m), [1.9, 1.9], [3.1, 3.1], SelectMode::Vertex, false);
        assert_eq!(c.vert_count(), 4, "without extend the old selection goes");
        assert!(!c.verts[0] && c.verts[15]);
        let fa = none.box_select(&m, top(&m), [0.4, 0.4], [0.6, 0.6], SelectMode::Face, false);
        let fb = fa.box_select(&m, top(&m), [2.4, 2.4], [2.6, 2.6], SelectMode::Face, true);
        assert_eq!(fb.faces.len(), 2);
    }

    #[test]
    fn circle_select_picks_vertices_edges_and_faces_by_their_middle() {
        let m = grid();
        let none = Selection::none(16);
        // Radius 0.6 round vertex 5 (1, 1): that vertex only.
        let c = Region::Circle { c: [1.0, 1.0], r: 0.6 };
        let v = none.region_select(&m, top(&m), &c, SelectMode::Vertex, false);
        assert_eq!(v.verts.iter().filter(|b| **b).count(), 1);
        assert!(v.verts[5]);
        // Edge mode: every edge the circle reaches (the four edges meeting at vertex 5).
        let e = none.region_select(&m, top(&m), &c, SelectMode::Edge, false);
        assert_eq!(e.edges.len(), 4);
        // Face mode takes faces by middle: the circle is 0.7 from the middle (0.5, 0.5) of face 0, 0.6 radius misses it ...
        assert!(none.region_select(&m, top(&m), &c, SelectMode::Face, false).faces.is_empty());
        // ... a bigger one reaches the middles of all four faces round the vertex.
        let big = Region::Circle { c: [1.0, 1.0], r: 0.8 };
        assert_eq!(none.region_select(&m, top(&m), &big, SelectMode::Face, false).faces.len(), 4);
    }

    #[test]
    fn lasso_select_picks_what_is_inside_and_ignores_a_degenerate_lasso() {
        let m = grid();
        let none = Selection::none(16);
        let l = Region::Lasso(vec![[-0.1, -0.1], [1.1, -0.1], [1.1, 1.1], [-0.1, 1.1]]);
        assert_eq!(none.region_select(&m, top(&m), &l, SelectMode::Vertex, false).vert_count(), 4);
        // an L-shaped lasso: vertex 5 (1, 1) is inside the notch, so it is NOT picked
        let l2 = Region::Lasso(vec![[-0.1, -0.1], [2.1, -0.1], [2.1, 0.5], [0.5, 0.5], [0.5, 2.1], [-0.1, 2.1]]);
        let v = none.region_select(&m, top(&m), &l2, SelectMode::Vertex, false);
        assert!(v.verts[0] && v.verts[1] && v.verts[2] && v.verts[4] && v.verts[8] && !v.verts[5]);
        // two points make no lasso: nothing is picked and extend keeps what was there
        let bad = Region::Lasso(vec![[0.0, 0.0], [1.0, 1.0]]);
        let keep = v.region_select(&m, top(&m), &bad, SelectMode::Vertex, true);
        assert_eq!(keep.vert_count(), v.vert_count());
        assert_eq!(v.region_select(&m, top(&m), &bad, SelectMode::Vertex, false).vert_count(), 0);
    }

    #[test]
    fn region_intersect_keeps_only_what_both_have() {
        let m = grid();
        let all = Selection::from_verts(&m, vec![true; 16]);
        let c = Region::Circle { c: [1.0, 1.0], r: 0.6 };
        let one = all.region_intersect(&m, top(&m), &c, SelectMode::Vertex);
        assert_eq!(one.vert_count(), 1);
        assert!(one.verts[5]);
        // what was not selected before cannot come in
        let none = Selection::none(16).region_intersect(&m, top(&m), &c, SelectMode::Vertex);
        assert_eq!(none.vert_count(), 0);
        let f = Selection::from_faces(&m, &[0usize, 8].into_iter().collect()).region_intersect(&m, top(&m), &Region::Circle { c: [0.5, 0.5], r: 0.2 }, SelectMode::Face);
        assert_eq!(f.faces.iter().copied().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn region_subtract_takes_out_only_what_the_region_picks() {
        let m = grid();
        let all = Selection::from_verts(&m, vec![true; 16]);
        let c = Region::Circle { c: [1.0, 1.0], r: 0.6 };
        let out = all.region_subtract(&m, top(&m), &c, SelectMode::Vertex);
        assert_eq!(out.vert_count(), 15);
        assert!(!out.verts[5]);
    }

    #[test]
    fn ctrl_click_and_ctrl_box_take_items_out_and_keep_the_rest() {
        let m = cube();
        // Click: one picked vertex out, the others stay; an unpicked one changes nothing.
        let all = Selection::none(8).box_select(&m, |v| Some([v as f32, 0.0]), [-1.0, -1.0], [8.0, 1.0], SelectMode::Vertex, false);
        assert_eq!(all.vert_count(), 8);
        assert_eq!(all.remove_vert(&m, 3).vert_count(), 7);
        let one = Selection::none(8).toggle_vert(&m, 2);
        assert_eq!(one.remove_vert(&m, 5).vert_count(), 1);
        // Edge and face click.
        let e = Selection::none(8).toggle_edge(&m, 0, 1).toggle_edge(&m, 1, 2);
        assert_eq!(e.remove_edge(&m, 1, 0).edges.len(), 1);
        let f = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 1);
        assert_eq!(f.remove_face(&m, 0).faces.len(), 1);
        // Box: vertices 0..3 sit inside the box, so they leave; 4..7 stay picked.
        let rest = all.box_subtract(&m, |v| Some([v as f32, 0.0]), [-0.5, -1.0], [3.5, 1.0], SelectMode::Vertex);
        assert_eq!(rest.vert_count(), 4);
        assert!((4..8).all(|v| rest.verts[v]));
        // An empty box changes nothing.
        let same = all.box_subtract(&m, |v| Some([v as f32, 0.0]), [20.0, 20.0], [30.0, 30.0], SelectMode::Vertex);
        assert_eq!(same.vert_count(), 8);
    }

    #[test]
    fn box_select_skips_unprojectable_and_non_finite_points() {
        let m = grid();
        let none = Selection::none(16);
        // Vertex 5 is "behind the camera".
        let p = |v: usize| if v == 5 { None } else { Some([m.pos[v][0], m.pos[v][1]]) };
        let v = none.box_select(&m, p, [-0.1, -0.1], [1.1, 1.1], SelectMode::Vertex, false);
        assert_eq!(v.vert_count(), 3);
        let f = none.box_select(&m, p, [0.4, 0.4], [0.6, 0.6], SelectMode::Face, false);
        assert!(f.faces.is_empty(), "a face with a corner that does not project is never picked");
        let nan = none.box_select(&m, top(&m), [f32::NAN, 0.0], [1.0, 1.0], SelectMode::Vertex, false);
        assert_eq!(nan.vert_count(), 0);
        let inf = none.box_select(&m, |_| Some([f32::INFINITY, 0.0]), [0.0, 0.0], [1.0, 1.0], SelectMode::Vertex, false);
        assert_eq!(inf.vert_count(), 0);
    }

    #[test]
    fn two_adjacent_faces_give_the_strip_through_them() {
        let m = grid();
        let row = Selection::none(16).toggle_face(&m, 0).toggle_face(&m, 1).face_loops_from_faces(&m);
        assert_eq!(row.faces.iter().copied().collect::<Vec<_>>(), vec![0, 1, 2], "the whole bottom row");
        let col = Selection::none(16).toggle_face(&m, 3).toggle_face(&m, 6).face_loops_from_faces(&m);
        assert_eq!(col.faces.iter().copied().collect::<Vec<_>>(), vec![0, 3, 6], "the whole left column");
        let mid = Selection::none(16).toggle_face(&m, 4).toggle_face(&m, 5).face_loops_from_faces(&m);
        assert_eq!(mid.faces.iter().copied().collect::<Vec<_>>(), vec![3, 4, 5], "the middle row");
    }

    #[test]
    fn on_a_cube_two_adjacent_faces_close_a_ring_of_four() {
        let m = cube();
        let s = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 2).face_loops_from_faces(&m);
        assert_eq!(s.faces.iter().copied().collect::<Vec<_>>(), vec![0, 1, 2, 3], "bottom, top, front, back");
        let s = Selection::none(8).toggle_face(&m, 2).toggle_face(&m, 4).face_loops_from_faces(&m);
        assert_eq!(s.faces.iter().copied().collect::<Vec<_>>(), vec![2, 3, 4, 5], "front, back, right, left");
    }

    #[test]
    fn lone_faces_and_non_quads_keep_their_selection() {
        let m = grid();
        let one = Selection::none(16).toggle_face(&m, 4);
        assert_eq!(one.face_loops_from_faces(&m).faces, one.faces, "no neighbour, no direction");
        let apart = Selection::none(16).toggle_face(&m, 0).toggle_face(&m, 8);
        assert_eq!(apart.face_loops_from_faces(&m).faces, apart.faces);
        assert_eq!(counts(&Selection::none(16).face_loops_from_faces(&m)), (0, 0, 0));
        let tri = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]], vec![vec![0, 1, 2], vec![1, 3, 2]]);
        let s = Selection::none(4).toggle_face(&tri, 0).toggle_face(&tri, 1);
        assert_eq!(s.face_loops_from_faces(&tri).faces, s.faces, "triangles are never crossed");
    }

    /// Points 0..n in a row with no faces, joined by loose edges along `chain` (pairs).
    fn wire(n: usize, chain: &[(usize, usize)]) -> EditMesh {
        let mut m = EditMesh::new((0..n).map(|i| [i as f32, 0., 0.]).collect(), Vec::new());
        m.loose = chain.iter().map(|(a, b)| (*a.min(b), *a.max(b))).collect();
        m
    }

    #[test]
    fn a_loose_chain_loops_end_to_end_and_a_closed_ring_comes_back_round() {
        let m = wire(5, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
        let s = Selection::none(5).toggle_edge(&m, 2, 3).edge_loops(&m);
        assert_eq!(counts(&s), (5, 4, 0));
        let ring = wire(4, &[(0, 1), (1, 2), (2, 3), (3, 0)]);
        let s = Selection::none(4).toggle_edge(&ring, 0, 1).edge_loops(&ring);
        assert_eq!(counts(&s), (4, 4, 0));
    }

    #[test]
    fn a_loose_loop_stops_at_a_fork_and_at_a_face() {
        // 0-1-2 with a third edge 1-3 at 1: the loop through 0-1 stops at the fork.
        let m = wire(4, &[(0, 1), (1, 2), (1, 3)]);
        let s = Selection::none(4).toggle_edge(&m, 0, 1).edge_loops(&m);
        assert_eq!(s.edges, BTreeSet::from([(0, 1)]));
        // A whisker 16-17-18 hanging off grid corner 15 stops at the corner, and the grid loop
        // through 15 does not run onto the whisker.
        let mut g = grid();
        g.pos.extend([[4., 4., 0.], [5., 4., 0.]]);
        g.loose = BTreeSet::from([(15, 16), (16, 17)]);
        let s = Selection::none(18).toggle_edge(&g, 16, 17).edge_loops(&g);
        assert_eq!(s.edges, BTreeSet::from([(15, 16), (16, 17)]));
        let s = Selection::none(18).toggle_edge(&g, 1, 5).edge_loops(&g);
        assert!(s.edges.iter().all(|e| !g.loose.contains(e)));
        assert_eq!(s.edges.len(), 3);
    }

    #[test]
    fn select_more_and_less_go_through_loose_edges() {
        let m = wire(5, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
        let s = Selection::none(5).toggle_vert(&m, 2).select_more(&m);
        assert_eq!(s.verts, vec![false, true, true, true, false]);
        assert_eq!(counts(&s), (3, 2, 0));
        let back = s.select_less(&m);
        assert_eq!(back.verts, vec![false, false, true, false, false]);
        // From the grid corner out along a whisker, and back.
        let mut g = grid();
        g.pos.push([4., 4., 0.]);
        g.loose = BTreeSet::from([(15, 16)]);
        let s = Selection::none(17).toggle_vert(&g, 15).select_more(&g);
        assert!(s.verts[16] && s.edges.contains(&(15, 16)));
        // Less drops the grid ring (11, 14); the corner keeps all its neighbours and the whisker
        // tip's only neighbour is picked, so both stay.
        let less = s.select_less(&g);
        let on: Vec<usize> = (0..17).filter(|v| less.verts[*v]).collect();
        assert_eq!(on, vec![15, 16]);
    }
}
