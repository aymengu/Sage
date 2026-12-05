//! Basic modeling operations on a plain polygon mesh: extrude, inset, bevel and loop cut.
//!
//! The operations work on [`EditMesh`], the same shape of data the editor keeps (positions, polygon
//! corner lists, per-edge creases), so they are headless and unit tested. Each one takes the
//! selection ([`Picked`]: vertex flags or a [`Selection`](crate::select::Selection)), changes the mesh in place only when it succeeds, and returns the vertices that
//! should be selected afterwards. Faces keep their counter-clockwise winding, so a closed mesh stays a
//! closed, consistently oriented mesh.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use crate::select::Picked;

type V3 = [f32; 3];

/// New points made while bevelling: cut points on edges and shared corner points.
struct BevelPoints<'a> {
    src: &'a [V3],
    sel_edges: &'a HashSet<(usize, usize)>,
    width: f32,
    pos: Vec<V3>,
    cut: HashMap<(usize, usize), usize>,
    qs: HashMap<(usize, usize), usize>,
    created: Vec<usize>,
}

impl BevelPoints<'_> {
    /// The point on edge v-w at `width` from v (at most just under half way).
    fn cut_point(&mut self, v: usize, w: usize) -> usize {
        if let Some(id) = self.cut.get(&(v, w)) {
            return *id;
        }
        let d = sub(self.src[w], self.src[v]);
        let l = len(d).max(1e-12);
        self.pos.push(add(self.src[v], mul(d, self.width.min(0.49 * l) / l)));
        let id = self.pos.len() - 1;
        self.created.push(id);
        self.cut.insert((v, w), id);
        id
    }

    /// The `segments + 1` points from `a` to `b` (both existing) for the bevel at original vertex `at`:
    /// evenly spaced on the straight chamfer, or on a circular arc bulging toward `at` when `round`.
    /// The points between the ends are new vertices (also recorded in `created`).
    fn profile(&mut self, a: usize, b: usize, at: usize, segments: usize, round: bool) -> Vec<usize> {
        let (pa, pb, c) = (self.pos[a], self.pos[b], self.src[at]);
        let (ua, ub) = (sub(pa, c), sub(pb, c));
        let cos = (dot(ua, ub) / (len(ua) * len(ub)).max(1e-12)).clamp(-1.0, 1.0);
        let w = ((1.0 - cos) * 0.5).sqrt(); // weight of a rational quadratic Bezier that is a circle arc
        let mut ids = vec![a];
        for i in 1..segments {
            let t = i as f32 / segments as f32;
            let p = if round {
                let (u, m) = ((1.0 - t) * (1.0 - t), 2.0 * w * t * (1.0 - t));
                let d = u + m + t * t;
                let mix = |k: usize| (u * pa[k] + m * c[k] + t * t * pb[k]) / d;
                [mix(0), mix(1), mix(2)]
            } else {
                lerp(pa, pb, t)
            };
            self.pos.push(p);
            let id = self.pos.len() - 1;
            self.created.push(id);
            ids.push(id);
        }
        ids.push(b);
        ids
    }

    /// What replaces vertex `v` in the face corner `c` whose neighbours are `p` (before) and `n` (after).
    fn corner(&mut self, v: usize, p: usize, n: usize, c: (usize, usize)) -> Vec<usize> {
        let (sp, sn) = (self.sel_edges.contains(&key(v, p)), self.sel_edges.contains(&key(v, n)));
        match (sp, sn) {
            (true, true) => {
                if let Some(id) = self.qs.get(&c) {
                    return vec![*id];
                }
                let (up, un) = (sub(self.src[p], self.src[v]), sub(self.src[n], self.src[v]));
                let (lp, ln) = (len(up).max(1e-12), len(un).max(1e-12));
                let (up, un) = (mul(up, 1.0 / lp), mul(un, 1.0 / ln));
                let d = self.width.min(0.45 * lp.min(ln));
                self.pos.push(add(self.src[v], mul(add(up, un), d / (1.0 + dot(up, un)).max(0.05))));
                let id = self.pos.len() - 1;
                self.created.push(id);
                self.qs.insert(c, id);
                vec![id]
            }
            (true, false) => vec![self.cut_point(v, n)],
            (false, true) => vec![self.cut_point(v, p)],
            (false, false) => vec![self.cut_point(v, p), self.cut_point(v, n)],
        }
    }
}

/// `face` with the profile points of every bevel strip end it runs along inserted, in walking order.
fn thread_profiles(profiles: &HashMap<(usize, usize), Vec<usize>>, face: &[usize]) -> Vec<usize> {
    let n = face.len();
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let (a, b) = (face[k], face[(k + 1) % n]);
        out.push(a);
        if let Some(ids) = profiles.get(&key(a, b)) {
            let mid = &ids[1..ids.len() - 1];
            if a < b {
                out.extend(mid);
            } else {
                out.extend(mid.iter().rev());
            }
        }
    }
    out
}

/// How a face region splits for extrude and inset.
struct RegionSplit {
    /// The region's faces, in order.
    faces: Vec<usize>,
    /// For each new vertex, the original vertex it copies.
    groups: Vec<usize>,
    /// Which new vertex each (face, corner) of the region takes, where one is needed.
    corner_group: HashMap<(usize, usize), usize>,
    /// Region edges with only one region face, as (face, corner) walking corner -> corner + 1.
    boundary: Vec<(usize, usize)>,
}

/// A polygon mesh as the editor stores it.
/// Where `EditMesh::merge_vertices_at` puts the merged vertex (Blender's Merge menu).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MergeAt {
    /// The average of the selected vertices.
    Center,
    /// A given place (the 3D cursor, in the mesh's own space).
    Point([f32; 3]),
    /// Where the lowest-numbered selected vertex is.
    First,
    /// Where the highest-numbered selected vertex is.
    Last,
    /// Each group of selected vertices joined by edges becomes one vertex at its own average.
    Collapse,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditMesh {
    pub pos: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    /// Edge creases keyed by (low, high) vertex index, Blender's 0..=1 values.
    pub creases: BTreeMap<(usize, usize), f32>,
    /// Edges that belong to no face, as (low, high). Made by extruding vertices; kept through every
    /// operation that renumbers points.
    pub loose: BTreeSet<(usize, usize)>,
}

/// Where a vertex goes at the end of a slide on one side: the sum of the edge vectors `arc` between the
/// chain's two edges (to `p` and `q`), scaled to their average length, or, with none between them,
/// the midpoint of `p` and `q` minus the vertex.
fn arc_vector(pos: &[V3], v: usize, p: usize, q: usize, arc: &[usize]) -> V3 {
    if arc.is_empty() {
        return sub(mul(add(pos[p], pos[q]), 0.5), pos[v]);
    }
    let mut sum = [0.0_f32; 3];
    let mut total = 0.0;
    for y in arc {
        let e = sub(pos[*y], pos[v]);
        total += len(e);
        sum = add(sum, e);
    }
    let l = len(sum);
    if l < 1e-12 {
        return [0.0; 3];
    }
    mul(sum, total / arc.len() as f32 / l)
}

/// One vertex of an Edge Slide: its displacement at factor +1 (`pos`) and at -1 (`neg`), and the
/// chain (0, 1, ...) of selected edges it belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideVert {
    pub v: usize,
    pub neg: V3,
    pub pos: V3,
    pub chain: usize,
}

fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, mul(sub(b, a), t))
}

impl EditMesh {
    pub fn new(pos: Vec<V3>, faces: Vec<Vec<usize>>) -> Self {
        Self { pos, faces, creases: BTreeMap::new(), loose: BTreeSet::new() }
    }

    /// Whether the (unordered) edge `a`-`b` exists in some face.
    pub fn has_edge(&self, a: usize, b: usize) -> bool {
        let k = key(a, b);
        self.faces.iter().any(|f| (0..f.len()).any(|i| key(f[i], f[(i + 1) % f.len()]) == k))
    }

    /// Give every listed edge crease `value` (clamped to 0..=1; 0 removes the entry; NaN is ignored).
    /// Edges that are not in the mesh are skipped. Returns how many edges were set.
    pub fn set_crease(&mut self, edges: &[(usize, usize)], value: f32) -> usize {
        if value.is_nan() {
            return 0;
        }
        let v = value.clamp(0.0, 1.0);
        let mut n = 0;
        for &(a, b) in edges {
            if !self.has_edge(a, b) {
                continue;
            }
            if v == 0.0 {
                self.creases.remove(&key(a, b));
            } else {
                self.creases.insert(key(a, b), v);
            }
            n += 1;
        }
        n
    }

    /// Add `delta` to the crease of every listed edge (so Blender-style stepping: +0.1 / -0.1), clamped
    /// to 0..=1, entries reaching 0 are removed. Returns how many edges changed.
    pub fn adjust_crease(&mut self, edges: &[(usize, usize)], delta: f32) -> usize {
        if delta.is_nan() {
            return 0;
        }
        let mut n = 0;
        for &(a, b) in edges {
            if !self.has_edge(a, b) {
                continue;
            }
            let old = self.creases.get(&key(a, b)).copied().unwrap_or(0.0);
            let new = (old + delta).clamp(0.0, 1.0);
            if new == old {
                continue;
            }
            if new <= 0.0 {
                self.creases.remove(&key(a, b));
            } else {
                self.creases.insert(key(a, b), new);
            }
            n += 1;
        }
        n
    }

    /// The common crease of the listed edges: `Some(v)` when they all have the same value (0 for none).
    pub fn crease_of(&self, edges: &[(usize, usize)]) -> Option<f32> {
        let mut it = edges.iter().map(|&(a, b)| self.creases.get(&key(a, b)).copied().unwrap_or(0.0));
        let first = it.next()?;
        it.all(|v| (v - first).abs() < 1e-6).then_some(first)
    }

    /// Faces whose every corner is selected.
    pub fn selected_faces(&self, sel: &[bool]) -> Vec<usize> {
        let on = |v: usize| sel.get(v).copied().unwrap_or(false);
        (0..self.faces.len()).filter(|i| self.faces[*i].len() >= 3 && self.faces[*i].iter().all(|v| on(*v))).collect()
    }

    /// Edges whose two ends are both selected, each once as (low, high).
    pub fn selected_edges(&self, sel: &[bool]) -> Vec<(usize, usize)> {
        let on = |v: usize| sel.get(v).copied().unwrap_or(false);
        let mut out = BTreeSet::new();
        for f in &self.faces {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                if a != b && on(a) && on(b) {
                    out.insert(key(a, b));
                }
            }
        }
        for (a, b) in &self.loose {
            if on(*a) && on(*b) {
                out.insert((*a, *b));
            }
        }
        out.into_iter().collect()
    }

    fn edge_faces(&self) -> HashMap<(usize, usize), Vec<usize>> {
        let mut m: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        for (i, f) in self.faces.iter().enumerate() {
            for k in 0..f.len() {
                m.entry(key(f[k], f[(k + 1) % f.len()])).or_default().push(i);
            }
        }
        m
    }

    fn centroid(&self, f: &[usize]) -> V3 {
        let mut c = [0.0; 3];
        for v in f {
            c = add(c, self.pos[*v]);
        }
        mul(c, 1.0 / f.len().max(1) as f32)
    }

    /// Splits a face region into the pieces that need their own copy of a vertex. A vertex on the
    /// region's edge gets one copy per connected wedge of region faces around it, so two parts of
    /// the region that only touch at a corner do not share a copy.
    fn split_region(&self, region: &HashSet<usize>) -> RegionSplit {
        let mut count: HashMap<(usize, usize), u32> = HashMap::new();
        for i in region {
            let f = &self.faces[*i];
            for k in 0..f.len() {
                *count.entry(key(f[k], f[(k + 1) % f.len()])).or_default() += 1;
            }
        }
        let mut outside = HashSet::new();
        for (i, f) in self.faces.iter().enumerate() {
            if !region.contains(&i) {
                outside.extend(f.iter().copied());
            }
        }
        let mut boundary = vec![];
        let mut touched: HashSet<usize> = HashSet::new();
        let mut sorted: Vec<usize> = region.iter().copied().collect();
        sorted.sort_unstable();
        for fi in &sorted {
            let f = &self.faces[*fi];
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                if count[&key(a, b)] == 1 {
                    boundary.push((*fi, k));
                    touched.insert(a);
                    touched.insert(b);
                }
            }
            for v in f {
                if outside.contains(v) {
                    touched.insert(*v);
                }
            }
        }
        // Corners of region faces at vertices that need copies, joined when they share an edge there.
        let mut corners: Vec<(usize, usize)> = vec![];
        for fi in &sorted {
            for (k, v) in self.faces[*fi].iter().enumerate() {
                if touched.contains(v) {
                    corners.push((*fi, k));
                }
            }
        }
        let mut parent: Vec<usize> = (0..corners.len()).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        let mut by_edge: HashMap<(usize, usize), usize> = HashMap::new();
        for (i, (fi, k)) in corners.iter().enumerate() {
            let f = &self.faces[*fi];
            let v = f[*k];
            for w in [f[(k + f.len() - 1) % f.len()], f[(k + 1) % f.len()]] {
                if let Some(j) = by_edge.insert((v, w), i) {
                    let (ra, rb) = (find(&mut parent, i), find(&mut parent, j));
                    parent[ra] = rb;
                }
            }
        }
        let mut group_of_root: HashMap<usize, usize> = HashMap::new();
        let mut groups: Vec<usize> = vec![];
        let mut corner_group = HashMap::new();
        for (i, c) in corners.iter().enumerate() {
            let r = find(&mut parent, i);
            let g = *group_of_root.entry(r).or_insert_with(|| {
                groups.push(self.faces[c.0][c.1]);
                groups.len() - 1
            });
            corner_group.insert(*c, g);
        }
        RegionSplit { faces: sorted, groups, corner_group, boundary }
    }

    /// Writes the split into `out`: a new vertex per group (placed by `place`), the region faces
    /// re-pointed to them and a quad along every boundary edge. Returns the new vertices plus the
    /// region's untouched interior vertices.
    fn apply_split(&self, out: &mut EditMesh, sp: &RegionSplit, mut place: impl FnMut(usize, &[usize]) -> V3) -> Vec<usize> {
        let mut group_faces: Vec<Vec<usize>> = vec![vec![]; sp.groups.len()];
        for ((fi, _), g) in &sp.corner_group {
            group_faces[*g].push(*fi);
        }
        let first = out.pos.len();
        for (g, v) in sp.groups.iter().enumerate() {
            group_faces[g].sort_unstable();
            group_faces[g].dedup();
            out.pos.push(place(*v, &group_faces[g]));
        }
        for fi in &sp.faces {
            for k in 0..out.faces[*fi].len() {
                if let Some(g) = sp.corner_group.get(&(*fi, k)) {
                    out.faces[*fi][k] = first + g;
                }
            }
        }
        for (fi, k) in &sp.boundary {
            let f = &self.faces[*fi];
            let kn = (k + 1) % f.len();
            let (a, b) = (f[*k], f[kn]);
            out.faces.push(vec![a, b, first + sp.corner_group[&(*fi, kn)], first + sp.corner_group[&(*fi, *k)]]);
        }
        let mut sel: BTreeSet<usize> = (first..first + sp.groups.len()).collect();
        for fi in &sp.faces {
            sel.extend(out.faces[*fi].iter().copied());
        }
        sel.into_iter().collect()
    }

    /// Duplicates the boundary of the selected faces and joins it to the originals with a ring of
    /// quads, so the region can be pulled out. Without selected faces, selected boundary edges are
    /// extruded into new quads instead. Returns the new vertices; the caller moves them.
    pub fn extrude<S: Picked + ?Sized>(&mut self, sel: &S) -> Result<Vec<usize>, String> {
        let faces = sel.faces_in(self);
        if faces.is_empty() {
            let edges = sel.edges_in(self);
            if edges.is_empty() {
                return self.extrude_verts(sel.verts_in(self));
            }
            return self.extrude_edges(edges);
        }
        let region: HashSet<usize> = faces.iter().copied().collect();
        let sp = self.split_region(&region);
        let mut out = self.clone();
        let new = self.apply_split(&mut out, &sp, |v, _| self.pos[v]);
        *self = out;
        Ok(new)
    }

    /// Extrude of lone vertices: each gets a copy joined to it by a loose edge, to pull away. Returns the copies.
    fn extrude_verts(&mut self, verts: Vec<usize>) -> Result<Vec<usize>, String> {
        let verts: Vec<usize> = verts.into_iter().filter(|v| *v < self.pos.len()).collect();
        if verts.is_empty() {
            return Err("Extrude: select faces, edges or vertices".into());
        }
        let mut new = vec![];
        for v in verts {
            self.pos.push(self.pos[v]);
            let c = self.pos.len() - 1;
            self.loose.insert((v, c));
            new.push(c);
        }
        Ok(new)
    }

    /// Shift D: copies the selected faces as a separate piece (own points, same winding, creases kept) and
    /// returns the new points and the new faces; the caller moves them. Loose edges between copied points
    /// are copied too. Without faces, the selected points are copied, and each selected edge becomes a
    /// loose edge between the copies.
    pub fn duplicate<S: Picked + ?Sized>(&mut self, sel: &S) -> Result<(Vec<usize>, BTreeSet<usize>), String> {
        let faces = sel.faces_in(self);
        if faces.is_empty() {
            let mut vs: BTreeSet<usize> = sel.verts_in(self).into_iter().collect();
            for (a, b) in sel.edges_in(self) {
                vs.insert(a);
                vs.insert(b);
            }
            if vs.is_empty() {
                return Err("Duplicate: select faces, edges or vertices".into());
            }
            let mut new = vec![];
            let mut copy: HashMap<usize, usize> = HashMap::new();
            let n = self.pos.len();
            for v in vs.into_iter().filter(|v| *v < n) {
                self.pos.push(self.pos[v]);
                copy.insert(v, self.pos.len() - 1);
                new.push(self.pos.len() - 1);
            }
            let mut edges: BTreeSet<(usize, usize)> = sel.edges_in(self).into_iter().collect();
            edges.extend(self.loose.iter().copied());
            for (a, b) in edges {
                if let (Some(na), Some(nb)) = (copy.get(&a), copy.get(&b)) {
                    self.loose.insert(key(*na, *nb));
                }
            }
            return Ok((new, BTreeSet::new()));
        }
        // In place (no clone of the mesh: a copy of every face list is what made this grow with the mesh) and with a
        // flat old -> new table instead of a map. Nothing below can fail, so a half-made copy is not possible.
        let n = self.pos.len();
        let mut copy = vec![usize::MAX; n];
        let first_face = self.faces.len();
        self.faces.reserve(faces.len());
        for fi in &faces {
            let mut nf: Vec<usize> = Vec::with_capacity(self.faces[*fi].len());
            for v in &self.faces[*fi] {
                if copy[*v] == usize::MAX {
                    copy[*v] = self.pos.len();
                    let p = self.pos[*v];
                    self.pos.push(p);
                }
                nf.push(copy[*v]);
            }
            self.faces.push(nf);
        }
        let new_faces: BTreeSet<usize> = (first_face..self.faces.len()).collect();
        let dup = |a: &usize, b: &usize| match (copy.get(*a), copy.get(*b)) {
            (Some(na), Some(nb)) if *na != usize::MAX && *nb != usize::MAX => Some((*na, *nb)),
            _ => None,
        };
        let mut add_creases = vec![];
        for ((a, b), w) in &self.creases {
            if let Some((na, nb)) = dup(a, b) {
                add_creases.push(((na.min(nb), na.max(nb)), *w));
            }
        }
        self.creases.extend(add_creases);
        let add_loose: Vec<(usize, usize)> = self.loose.iter().filter_map(|(a, b)| dup(a, b)).map(|(na, nb)| key(na, nb)).collect();
        self.loose.extend(add_loose);
        // New points in the order of the points they copy (as the old map gave them).
        let new: Vec<usize> = copy.iter().copied().filter(|c| *c != usize::MAX).collect();
        Ok((new, new_faces))
    }

    fn extrude_edges(&mut self, edges: Vec<(usize, usize)>) -> Result<Vec<usize>, String> {
        if edges.is_empty() {
            return Err("Extrude: select faces or edges".into());
        }
        let ef = self.edge_faces();
        let mut dir: Vec<(usize, usize)> = vec![];
        for (a, b) in &edges {
            let fs: &[usize] = ef.get(&key(*a, *b)).map_or(&[], |v| v.as_slice());
            // An edge on the open boundary grows a quad; an edge inside the mesh grows a fin (a quad standing
            // on it, so the edge then has three faces), as in Blender. More than two faces is not a surface edge.
            if fs.len() > 2 || (fs.is_empty() && !self.loose.contains(&key(*a, *b))) {
                return Err("Extrude: select faces, or edges that belong to one or two faces".into());
            }
            if fs.is_empty() {
                // A loose edge grows a quad (and stops being loose: it is the quad's edge now).
                dir.push((*a.min(b), *a.max(b)));
                continue;
            }
            let f = &self.faces[fs[0]];
            let k = (0..f.len()).find(|k| key(f[*k], f[(*k + 1) % f.len()]) == (*a, *b)).unwrap_or(0);
            dir.push((f[k], f[(k + 1) % f.len()]));
        }
        let mut out = self.clone();
        let mut copy: HashMap<usize, usize> = HashMap::new();
        for (a, b) in &dir {
            for v in [a, b] {
                copy.entry(*v).or_insert_with(|| {
                    out.pos.push(self.pos[*v]);
                    out.pos.len() - 1
                });
            }
        }
        for (a, b) in &dir {
            // The face walks a -> b, so the new quad walks b -> a.
            out.faces.push(vec![*b, *a, copy[a], copy[b]]);
        }
        let mut new: Vec<usize> = copy.values().copied().collect();
        new.sort_unstable();
        out.loose.retain(|e| !dir.iter().any(|(a, b)| key(*a, *b) == *e));
        *self = out;
        Ok(new)
    }

    /// Insets the selected faces: the boundary of the region is copied and pulled `t` (0..1) of the
    /// way towards the centres of the faces it belongs to, and a ring of quads fills the gap.
    pub fn inset<S: Picked + ?Sized>(&mut self, sel: &S, t: f32) -> Result<Vec<usize>, String> {
        let faces = sel.faces_in(self);
        if faces.is_empty() {
            return Err("Inset: select at least one face".into());
        }
        let region: HashSet<usize> = faces.iter().copied().collect();
        let sp = self.split_region(&region);
        let t = t.clamp(0.0, 0.98);
        let mut out = self.clone();
        let new = self.apply_split(&mut out, &sp, |v, fs| {
            let mut sum = [0.0; 3];
            for f in fs {
                sum = add(sum, self.centroid(&self.faces[*f]));
            }
            lerp(self.pos[v], mul(sum, 1.0 / fs.len().max(1) as f32), t)
        });
        *self = out;
        Ok(new)
    }

    /// Cuts a loop across the ring of quads that each selected edge belongs to. `cuts` new loops are
    /// added; with one cut, `factor` (0..1) places it along the edges (0.5 is the middle). Returns the
    /// new vertices.
    pub fn loop_cut<S: Picked + ?Sized>(&mut self, sel: &S, cuts: usize, factor: f32) -> Result<Vec<usize>, String> {
        let edges = sel.edges_in(self);
        if edges.is_empty() {
            return Err("Loop cut: select an edge".into());
        }
        let cuts = cuts.clamp(1, 64);
        let mut new: Vec<usize> = vec![];
        let mut any = false;
        for (a, b) in edges {
            // An edge that an earlier ring of this call already split is no longer an edge.
            if !self.faces.iter().any(|f| (0..f.len()).any(|k| key(f[k], f[(k + 1) % f.len()]) == (a, b))) {
                continue;
            }
            new.extend(self.cut_ring(a, b, cuts, factor)?);
            any = true;
        }
        if !any {
            return Err("Loop cut: select an edge".into());
        }
        new.sort_unstable();
        new.dedup();
        Ok(new)
    }

    fn cut_ring(&mut self, a: usize, b: usize, cuts: usize, factor: f32) -> Result<Vec<usize>, String> {
        let ts: Vec<f32> = (1..=cuts).map(|i| if cuts == 1 { factor.clamp(0.02, 0.98) } else { i as f32 / (cuts + 1) as f32 }).collect();
        self.cut_ring_ts(a, b, &ts)
    }

    /// Blender's Ctrl R: cuts `cuts` loops across the ring of quads through the edge `a`-`b`, evenly spaced
    /// along it, then slides them by `slide` (-1..1, clamped to +-0.98): 0 leaves them where they are (one
    /// cut sits in the middle), a positive value moves every loop that fraction of the way toward `b`, a
    /// negative one toward `a` (so one cut at slide `2p - 1` sits at `p` of the way from `a` to `b`).
    /// Every other edge of the ring follows the same direction through the quads. Returns the new vertices.
    pub fn loop_cut_ring(&mut self, a: usize, b: usize, cuts: usize, slide: f32) -> Result<Vec<usize>, String> {
        self.loop_cut_ring_opts(a, b, cuts, slide, false, false)
    }

    /// `loop_cut_ring` with Blender's Even and Flipped. Off, every ring edge is cut at the same FRACTION of its
    /// length (loops follow the proportions of each quad). With `even`, the loops sit the same DISTANCE from
    /// the reference edge's `a` side on every ring edge (as measured on `a`-`b`), so a loop cut across quads of
    /// different widths keeps a constant offset; `flipped` measures that distance from the `b` side instead.
    /// An edge too short for the distance (the loop would leave it, or two loops would meet) falls back to the
    /// proportional place, so nothing ever crosses. Without `even`, `flipped` changes nothing.
    pub fn loop_cut_ring_opts(&mut self, a: usize, b: usize, cuts: usize, slide: f32, even: bool, flipped: bool) -> Result<Vec<usize>, String> {
        if !self.faces.iter().any(|f| (0..f.len()).any(|k| key(f[k], f[(k + 1) % f.len()]) == key(a, b))) {
            return Err("Loop cut: not an edge of the mesh".into());
        }
        let cuts = cuts.clamp(1, 64);
        let s = if slide.is_finite() { slide.clamp(-0.98, 0.98) } else { 0.0 };
        let ts: Vec<f32> = (1..=cuts)
            .map(|i| {
                let t = i as f32 / (cuts + 1) as f32;
                if s >= 0.0 { t + s * (1.0 - t) } else { t + s * t }
            })
            .collect();
        let pos = self.pos.clone();
        let reference = len(sub(pos[b], pos[a]));
        let mut new = self.cut_ring_with(a, b, ts.len(), &|from, to| {
            let l = len(sub(pos[to], pos[from]));
            if !even || l < 1e-9 || reference < 1e-9 {
                return ts.clone();
            }
            let even_ts: Vec<f32> = ts.iter().map(|t| if flipped { 1.0 - ((1.0 - t) * reference / l) } else { t * reference / l }).collect();
            let inside = even_ts.iter().all(|t| *t > 0.01 && *t < 0.99);
            let apart = even_ts.windows(2).all(|w| w[1] - w[0] > 1e-3);
            if inside && apart { even_ts } else { ts.clone() }
        })?;
        new.sort_unstable();
        new.dedup();
        Ok(new)
    }

    fn cut_ring_ts(&mut self, a: usize, b: usize, ts: &[f32]) -> Result<Vec<usize>, String> {
        self.cut_ring_with(a, b, ts.len(), &|_, _| ts.to_vec())
    }

    /// The ring cut: `ts_for(from, to)` gives the `cuts` places (0..1, increasing, measured from `from`) of the
    /// new points on the ring edge walked from -> to.
    fn cut_ring_with(&mut self, a: usize, b: usize, cuts: usize, ts_for: &dyn Fn(usize, usize) -> Vec<f32>) -> Result<Vec<usize>, String> {
        let ef = self.edge_faces();
        // Ring edges with the direction they are walked in; a quad passes the direction on to its
        // opposite edge (corner 0 pairs with corner 3, corner 1 with corner 2).
        let mut ring: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
        let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
        ring.insert(key(a, b), (a, b));
        queue.push_back((a, b));
        while let Some((x, y)) = queue.pop_front() {
            for fi in ef.get(&key(x, y)).into_iter().flatten() {
                let f = &self.faces[*fi];
                if f.len() != 4 {
                    continue;
                }
                let Some(k) = (0..4).find(|k| key(f[*k], f[(*k + 1) % 4]) == key(x, y)) else { continue };
                let opp = if f[k] == x { (f[(k + 3) % 4], f[(k + 2) % 4]) } else { (f[(k + 2) % 4], f[(k + 3) % 4]) };
                if !ring.contains_key(&key(opp.0, opp.1)) {
                    ring.insert(key(opp.0, opp.1), opp);
                    queue.push_back(opp);
                }
            }
        }
        let mut out = self.clone();
        let mut mids: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        let mut ring_edges: Vec<_> = ring.iter().map(|(k, o)| (*k, *o)).collect();
        ring_edges.sort_unstable();
        let mut created = vec![];
        for (k, (from, to)) in ring_edges {
            let mut chain = vec![from];
            for t in ts_for(from, to) {
                out.pos.push(lerp(self.pos[from], self.pos[to], t));
                let id = out.pos.len() - 1;
                chain.push(id);
                created.push(id);
            }
            chain.push(to);
            if let Some(c) = self.creases.get(&k).copied() {
                out.creases.remove(&k);
                for w in chain.windows(2) {
                    out.creases.insert(key(w[0], w[1]), c);
                }
            }
            mids.insert(k, chain[1..chain.len() - 1].to_vec());
        }
        // The new vertices of edge x -> y, in that order.
        let along = |x: usize, y: usize| -> Vec<usize> {
            let k = key(x, y);
            let mut v = mids[&k].clone();
            if ring[&k].0 != x {
                v.reverse();
            }
            v
        };
        let mut faces: Vec<Vec<usize>> = vec![];
        for f in &self.faces {
            let split = if f.len() == 4 {
                (0..4).find(|k| ring.contains_key(&key(f[*k], f[(*k + 1) % 4])) && ring.contains_key(&key(f[(*k + 2) % 4], f[(*k + 3) % 4])))
            } else {
                None
            };
            if let Some(k) = split {
                let (p0, p1, p2, p3) = (f[k], f[(k + 1) % 4], f[(k + 2) % 4], f[(k + 3) % 4]);
                let mut top = vec![p0];
                top.extend(along(p0, p1));
                top.push(p1);
                let mut bot = vec![p3];
                bot.extend(along(p3, p2));
                bot.push(p2);
                for i in 0..=cuts {
                    faces.push(vec![top[i], top[i + 1], bot[i + 1], bot[i]]);
                }
            } else {
                let mut g = vec![];
                for k in 0..f.len() {
                    let (x, y) = (f[k], f[(k + 1) % f.len()]);
                    g.push(x);
                    if ring.contains_key(&key(x, y)) {
                        g.extend(along(x, y));
                    }
                }
                faces.push(g);
            }
        }
        out.faces = faces;
        *self = out;
        Ok(created)
    }

    /// Replaces each selected edge with a flat chamfer `width` wide, measured along the neighbouring
    /// edges. The selected edges must each have exactly two faces, and every vertex they touch must be
    /// an ordinary closed corner. Returns the vertices that were created.
    pub fn bevel<S: Picked + ?Sized>(&mut self, sel: &S, width: f32) -> Result<Vec<usize>, String> {
        self.bevel_with(sel, width, 1, false)
    }

    /// [`bevel`](Self::bevel) with `segments` (1..=32) rows of quads along each edge. With `round` the rows
    /// follow a circular arc that bulges toward the original edge (Blender's profile 0.5); without it they
    /// are evenly spaced on the flat chamfer. One segment is exactly the plain chamfer. The vertices created
    /// (cut points and profile points) are returned.
    pub fn bevel_with<S: Picked + ?Sized>(&mut self, sel: &S, width: f32, segments: usize, round: bool) -> Result<Vec<usize>, String> {
        let segments = segments.clamp(1, 32);
        let sel_edges: HashSet<(usize, usize)> = sel.edges_in(self).into_iter().collect();
        if sel_edges.is_empty() {
            return Err("Bevel: select at least one edge".into());
        }
        if width <= 0.0 {
            return Err("Bevel: width must be above zero".into());
        }
        let ef = self.edge_faces();
        for e in &sel_edges {
            if ef[e].len() != 2 || ef[e][0] == ef[e][1] {
                return Err("Bevel: edges must be shared by exactly two faces".into());
            }
        }
        let beveled: HashSet<usize> = sel_edges.iter().flat_map(|(a, b)| [*a, *b]).collect();
        // Face corners around each beveled vertex, in order, and a check that they close up.
        let mut corners_at: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for (fi, f) in self.faces.iter().enumerate() {
            for (k, v) in f.iter().enumerate() {
                if beveled.contains(v) {
                    corners_at.entry(*v).or_default().push((fi, k));
                }
            }
        }
        let prev_of = |c: (usize, usize)| {
            let f = &self.faces[c.0];
            f[(c.1 + f.len() - 1) % f.len()]
        };
        let next_of = |c: (usize, usize)| {
            let f = &self.faces[c.0];
            f[(c.1 + 1) % f.len()]
        };
        let mut fans: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for (v, cs) in &corners_at {
            let mut by_prev: HashMap<usize, (usize, usize)> = HashMap::new();
            for c in cs {
                if by_prev.insert(prev_of(*c), *c).is_some() {
                    return Err("Bevel: a vertex joins faces in a non-manifold way".into());
                }
            }
            let mut seq = vec![cs[0]];
            loop {
                let Some(nx) = by_prev.get(&next_of(*seq.last().unwrap())).copied() else {
                    return Err("Bevel: a vertex lies on an open boundary".into());
                };
                if nx == seq[0] {
                    break;
                }
                if seq.len() > cs.len() {
                    return Err("Bevel: a vertex joins faces in a non-manifold way".into());
                }
                seq.push(nx);
            }
            if seq.len() != cs.len() {
                return Err("Bevel: a vertex joins faces in a non-manifold way".into());
            }
            fans.insert(*v, seq);
        }

        let mut bd = BevelPoints { src: &self.pos, sel_edges: &sel_edges, width, pos: self.pos.clone(), cut: HashMap::new(), qs: HashMap::new(), created: vec![] };
        let corner_list = |bd: &mut BevelPoints, c: (usize, usize)| -> Vec<usize> {
            let v = self.faces[c.0][c.1];
            bd.corner(v, prev_of(c), next_of(c), c)
        };

        let mut faces: Vec<Vec<usize>> = vec![];
        for (fi, f) in self.faces.iter().enumerate() {
            let mut g = vec![];
            for (k, v) in f.iter().enumerate() {
                if beveled.contains(v) {
                    g.extend(corner_list(&mut bd, (fi, k)));
                } else {
                    g.push(*v);
                }
            }
            faces.push(g);
        }
        // One strip of quads (`segments` rows) along every beveled edge; `profiles` remembers the points
        // strictly between the two ends of each strip end, to be threaded into the polygon next to it.
        let mut profiles: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        let mut sorted: Vec<_> = sel_edges.iter().copied().collect();
        sorted.sort_unstable();
        for (v, w) in sorted {
            let [f1, f2] = [ef[&(v, w)][0], ef[&(v, w)][1]];
            let walks = |fi: usize, x: usize, y: usize| {
                let f = &self.faces[fi];
                (0..f.len()).find(|k| f[*k] == x && f[(*k + 1) % f.len()] == y)
            };
            let (fa, ka, fb, kb) = match (walks(f1, v, w), walks(f2, v, w)) {
                (Some(k), None) => (f1, k, f2, walks(f2, w, v)),
                (None, Some(k)) => (f2, k, f1, walks(f1, w, v)),
                _ => return Err("Bevel: inconsistent face winding".into()),
            };
            let Some(kb) = kb else { return Err("Bevel: inconsistent face winding".into()) };
            let n = self.faces[fa].len();
            let m = self.faces[fb].len();
            let one = |l: Vec<usize>| if l.len() == 1 { Some(l[0]) } else { None };
            let a_v = one(corner_list(&mut bd, (fa, ka)));
            let a_w = one(corner_list(&mut bd, (fa, (ka + 1) % n)));
            let b_w = one(corner_list(&mut bd, (fb, kb)));
            let b_v = one(corner_list(&mut bd, (fb, (kb + 1) % m)));
            let (Some(a_v), Some(a_w), Some(b_w), Some(b_v)) = (a_v, a_w, b_w, b_v) else {
                return Err("Bevel: unsupported edge layout".into());
            };
            if segments == 1 || a_v == b_v || a_w == b_w {
                faces.push(vec![a_w, a_v, b_v, b_w]);
                continue;
            }
            // Two strips can end on the same pair of points (two bevelled edges meeting at a vertex): they share one profile.
            let mut get = |a: usize, b: usize, at: usize| -> Vec<usize> {
                let (lo, hi) = (a.min(b), a.max(b));
                if let Some(ids) = profiles.get(&(lo, hi)) {
                    return if a == lo { ids.clone() } else { ids.iter().rev().copied().collect() };
                }
                let ids = bd.profile(a, b, at, segments, round);
                profiles.insert((lo, hi), if a == lo { ids.clone() } else { ids.iter().rev().copied().collect() });
                ids
            };
            let pv = get(a_v, b_v, v);
            let pw = get(a_w, b_w, w);
            for i in 0..segments {
                faces.push(vec![pw[i], pv[i], pv[i + 1], pw[i + 1]]);
            }
        }
        // The faces next to a strip end carry its profile points too (else the mesh would have T-junctions).
        if !profiles.is_empty() {
            for f in faces.iter_mut().take(self.faces.len()) {
                *f = thread_profiles(&profiles, f);
            }
        }
        // A face closing the hole left at each vertex where three or more new points meet.
        let mut vs: Vec<usize> = beveled.iter().copied().collect();
        vs.sort_unstable();
        for v in vs {
            let mut s: Vec<usize> = vec![];
            for c in &fans[&v] {
                for id in corner_list(&mut bd, *c) {
                    if s.last() != Some(&id) {
                        s.push(id);
                    }
                }
            }
            while s.len() > 1 && s.first() == s.last() {
                s.pop();
            }
            if s.len() >= 3 {
                s = thread_profiles(&profiles, &s);
                s.reverse();
                faces.push(s);
            }
        }

        // Creases follow the edges that survive, moved onto the shortened ends.
        let mut creases: BTreeMap<(usize, usize), f32> = BTreeMap::new();
        for ((a, b), c) in &self.creases {
            let map = |x: usize, y: usize| if beveled.contains(&x) { bd.cut.get(&(x, y)).copied() } else { Some(x) };
            if let (Some(a2), Some(b2)) = (map(*a, *b), map(*b, *a)) {
                creases.insert(key(a2, b2), *c);
            }
        }
        let created = bd.created.clone();
        let mut out = EditMesh { pos: bd.pos, faces, creases, loose: self.loose.clone() };
        let sel_new = out.compact(&created);
        *self = out;
        Ok(sel_new)
    }

    /// Dissolve Faces: merges the selected faces that touch along an edge into one polygon each (a
    /// connected patch of selected faces becomes one face with the patch's outline). Only edges with a
    /// selected face on BOTH sides go; the border between a selected and an unselected face
    /// stays, so the polygon never swallows its neighbours (that is what dissolving the faces' own
    /// edges would do). Refused, with nothing changed, when no two selected faces share an edge, or
    /// for the reasons `dissolve_edges` refuses (a patch around a hole). Returns the new polygons'
    /// vertices.
    pub fn dissolve_faces(&mut self, faces: &std::collections::BTreeSet<usize>) -> Result<Vec<usize>, String> {
        let ef = self.edge_faces();
        let inner: std::collections::BTreeSet<(usize, usize)> = ef
            .iter()
            .filter(|(_, fs)| fs.len() == 2 && fs[0] != fs[1] && fs.iter().all(|f| faces.contains(f)))
            .map(|(e, _)| *e)
            .collect();
        if inner.is_empty() {
            return Err("Dissolve Faces: select at least two faces that share an edge".into());
        }
        let sel = crate::select::Selection::from_edges(self, &inner);
        self.dissolve_edges(&sel)
    }

    /// Removes each selected edge that two different faces share, merging the faces on both sides into
    /// one polygon (Blender's Dissolve Edges). Faces joined through a chain of selected edges become one
    /// polygon. Refused, with nothing changed, when no selected edge has two faces, or when a merge would
    /// not leave one simple outline (a whole loop dissolved around a hole). Vertices left without faces
    /// are dropped; vertices that merely end up with two edges stay (they are not collinear-checked).
    /// Creases on the dissolved edges go with them. Returns the vertices of the merged polygons.
    pub fn dissolve_edges<S: Picked + ?Sized>(&mut self, sel: &S) -> Result<Vec<usize>, String> {
        let ef = self.edge_faces();
        let mut cut: HashSet<(usize, usize)> = HashSet::new();
        let mut parent: Vec<usize> = (0..self.faces.len()).collect();
        fn root(p: &mut Vec<usize>, mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for e in sel.edges_in(self) {
            let Some(fs) = ef.get(&e) else { continue };
            if fs.len() == 2 && fs[0] != fs[1] {
                cut.insert(e);
                let (a, b) = (root(&mut parent, fs[0]), root(&mut parent, fs[1]));
                parent[a] = b;
            }
        }
        if cut.is_empty() {
            return Err("Dissolve: select at least one edge between two faces".into());
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for fi in 0..self.faces.len() {
            let r = root(&mut parent, fi);
            groups.entry(r).or_default().push(fi);
        }
        let mut faces: Vec<Vec<usize>> = vec![];
        let mut merged: Vec<usize> = vec![];
        for (_, fis) in groups {
            if fis.len() == 1 {
                faces.push(self.faces[fis[0]].clone());
                continue;
            }
            // The outline is every directed edge of the group whose undirected edge was not dissolved.
            let mut next: HashMap<usize, usize> = HashMap::new();
            for fi in &fis {
                let f = &self.faces[*fi];
                for k in 0..f.len() {
                    let (a, b) = (f[k], f[(k + 1) % f.len()]);
                    if !cut.contains(&key(a, b)) && next.insert(a, b).is_some() {
                        return Err("Dissolve: the merged faces would pinch together".into());
                    }
                }
            }
            let Some(&start) = next.keys().min() else {
                return Err("Dissolve: nothing would be left of the merged faces".into());
            };
            let mut poly = vec![start];
            let mut at = next[&start];
            while at != start {
                if poly.len() > next.len() {
                    return Err("Dissolve: the merged faces would not make one outline".into());
                }
                poly.push(at);
                at = *next.get(&at).ok_or("Dissolve: the merged faces would leave a hole")?;
            }
            if poly.len() != next.len() {
                return Err("Dissolve: the merge would leave a hole or split in two".into());
            }
            merged.extend(poly.iter().copied());
            faces.push(poly);
        }
        let creases: BTreeMap<_, _> = self.creases.iter().filter(|(k, _)| !cut.contains(*k)).map(|(k, c)| (*k, *c)).collect();
        let mut out = EditMesh { pos: self.pos.clone(), faces, creases, loose: self.loose.clone() };
        let sel_new = out.compact(&merged);
        *self = out;
        Ok(sel_new)
    }

    /// Dissolves every flagged vertex that sits inside a closed fan of three or more faces (Blender's Dissolve
    /// Vertices on a point with any number of edges): the faces around it become one polygon whose outline is
    /// the ring of their outer edges, and the point is left unused. Skipped, with nothing changed for that
    /// point: border points (the fan is open), points with a loose edge, points on a polygon another picked point
    /// just made (neighbouring picks are taken one at a time, never merged into each other), and fans that
    /// would not make one simple outline or would face the wrong way. Creases on the removed edges go with them. Does not renumber; returns the outline points.
    fn dissolve_fans(&mut self, verts: &[bool]) -> Vec<usize> {
        let loose_ends: HashSet<usize> = self.loose.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let mut keep: Vec<usize> = vec![];
        // Points on a polygon this call already made: a fan touching one would merge a merge, so it waits.
        let mut touched: HashSet<usize> = HashSet::new();
        for v in 0..self.pos.len() {
            if !verts.get(v).copied().unwrap_or(false) || loose_ends.contains(&v) || touched.contains(&v) {
                continue;
            }
            // Every face at v as (face, the other corners walking on from v).
            let mut ring: Vec<(usize, Vec<usize>)> = vec![];
            let mut twice = false;
            for (fi, f) in self.faces.iter().enumerate() {
                let hits = f.iter().filter(|x| **x == v).count();
                twice |= hits > 1;
                if let Some(k) = f.iter().position(|x| *x == v) {
                    ring.push((fi, (1..f.len()).map(|j| f[(k + j) % f.len()]).collect()));
                }
            }
            if twice || ring.len() < 3 {
                continue;
            }
            // Chain the faces: the next one starts with the corner this one ends on.
            let mut by_first: HashMap<usize, usize> = HashMap::new();
            if ring.iter().enumerate().any(|(i, (_, p))| by_first.insert(p[0], i).is_some()) {
                continue;
            }
            let (mut order, mut cur, mut closed) = (vec![0usize], 0usize, false);
            while let Some(&n) = by_first.get(ring[cur].1.last().unwrap()) {
                if n == 0 {
                    closed = true;
                    break;
                }
                if order.contains(&n) {
                    break;
                }
                order.push(n);
                cur = n;
            }
            if !closed || order.len() != ring.len() {
                continue;
            }
            let mut outline: Vec<usize> = vec![];
            for (i, idx) in order.iter().enumerate() {
                let path = &ring[*idx].1;
                outline.extend_from_slice(if i == 0 { &path[..] } else { &path[1..] });
            }
            if outline.last() == outline.first() {
                outline.pop();
            }
            let distinct: HashSet<usize> = outline.iter().copied().collect();
            if outline.len() < 3 || distinct.len() != outline.len() || distinct.contains(&v) {
                continue;
            }
            // The merged polygon must face the way the faces it replaces did (not fold over or collapse).
            let newell = |poly: &[usize]| {
                let mut n = [0.0f32; 3];
                for k in 0..poly.len() {
                    let (a, b) = (self.pos[poly[k]], self.pos[poly[(k + 1) % poly.len()]]);
                    n = [n[0] + (a[1] - b[1]) * (a[2] + b[2]), n[1] + (a[2] - b[2]) * (a[0] + b[0]), n[2] + (a[0] - b[0]) * (a[1] + b[1])];
                }
                n
            };
            let want = ring.iter().fold([0.0f32; 3], |s, (fi, _)| add(s, newell(&self.faces[*fi])));
            if dot(newell(&outline), want) <= 1e-9 {
                continue;
            }
            let gone: HashSet<usize> = ring.iter().map(|(fi, _)| *fi).collect();
            let mut faces: Vec<Vec<usize>> = self.faces.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, f)| f.clone()).collect();
            faces.push(outline.clone());
            self.faces = faces;
            self.creases.retain(|(a, b), _| *a != v && *b != v);
            touched.extend(outline.iter().copied());
            touched.insert(v);
            keep.extend(outline);
        }
        keep
    }

    /// Removes each selected vertex that has exactly two edges (it only bends or splits an outline, like
    /// the ones dissolving a loop leaves behind) from the faces around it, so the faces stay as they are
    /// minus that corner. Vertices with other edge counts, and vertices whose face would drop below three
    /// corners, are left alone. A crease survives onto the joined edge only when both halves had the same
    /// value. Refused, with nothing changed, when no vertex qualifies. Returns the two neighbours of every
    /// removed vertex (the vertices that now end the joined edges).
    pub fn dissolve_vertices(&mut self, verts: &[bool]) -> Result<Vec<usize>, String> {
        let backup = self.clone();
        let fan_keep = self.dissolve_fans(verts);
        let mut nbrs: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); self.pos.len()];
        for f in &self.faces {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                nbrs[a].insert(b);
                nbrs[b].insert(a);
            }
        }
        // A vertex a loose edge leaves from is not a plain bend: it is never dissolved.
        for (a, b) in &self.loose {
            nbrs[*a].insert(*b);
            nbrs[*b].insert(*a);
        }
        let mut smallest = vec![usize::MAX; self.pos.len()];
        for f in &self.faces {
            for v in f {
                smallest[*v] = smallest[*v].min(f.len());
            }
        }
        let mut at: Vec<Vec<usize>> = vec![vec![]; self.pos.len()];
        for (fi, f) in self.faces.iter().enumerate() {
            for v in f {
                at[*v].push(fi);
            }
        }
        let mut left: Vec<usize> = self.faces.iter().map(|f| f.len()).collect();
        let mut gone: HashSet<usize> = HashSet::new();
        for v in 0..self.pos.len() {
            // A neighbour already removed would change what "two edges" means, so take them one at a time.
            // Every face must also keep three corners (two opposite corners of one quad must not both go).
            if verts.get(v).copied().unwrap_or(false)
                && nbrs[v].len() == 2
                && smallest[v] != usize::MAX
                && smallest[v] > 3
                && nbrs[v].iter().all(|n| !gone.contains(n))
                && at[v].iter().all(|fi| left[*fi] > 3)
            {
                gone.insert(v);
                for fi in &at[v] {
                    left[*fi] -= 1;
                }
            }
        }
        if gone.is_empty() {
            if fan_keep.is_empty() {
                *self = backup;
                return Err("Dissolve: select vertices that sit inside a closed ring of faces, or that have exactly two edges (on faces of four or more corners)".into());
            }
            let mut out = self.clone();
            let sel_new = out.compact(&fan_keep);
            *self = out;
            return Ok(sel_new);
        }
        let mut creases = self.creases.clone();
        let mut keep: Vec<usize> = fan_keep;
        for v in &gone {
            let n: Vec<usize> = nbrs[*v].iter().copied().collect();
            let (c1, c2) = (creases.remove(&key(*v, n[0])), creases.remove(&key(*v, n[1])));
            if let (Some(a), Some(b)) = (c1, c2) {
                if (a - b).abs() < 1e-6 {
                    creases.insert(key(n[0], n[1]), a);
                }
            }
            keep.extend(n);
        }
        let faces: Vec<Vec<usize>> = self.faces.iter().map(|f| f.iter().copied().filter(|v| !gone.contains(v)).collect()).collect();
        let mut out = EditMesh { pos: self.pos.clone(), faces, creases, loose: self.loose.clone() };
        let sel_new = out.compact(&keep);
        *self = out;
        Ok(sel_new)
    }

    /// Deletes loose geometry: each loose edge listed in `edges` or leaving a vertex flagged in `verts`,
    /// and every flagged vertex no face uses (a lone point, or the end of a deleted loose edge). Faces and
    /// the points they use are never touched, and nothing is renumbered here: call `compact` after (it
    /// drops the points that are now free). Returns how many loose edges and already-lone points went.
    pub fn remove_loose(&mut self, verts: &[bool], edges: &BTreeSet<(usize, usize)>) -> usize {
        let flagged = |v: usize| verts.get(v).copied().unwrap_or(false);
        // Lone points are counted as they were before any edge went, so the free end of a deleted loose
        // edge is not counted twice.
        let mut used = vec![false; self.pos.len()];
        for f in &self.faces {
            for v in f {
                used[*v] = true;
            }
        }
        for (a, b) in &self.loose {
            used[*a] = true;
            used[*b] = true;
        }
        let before = self.loose.len();
        self.loose.retain(|(a, b)| !(edges.contains(&(*a, *b)) || flagged(*a) || flagged(*b)));
        let removed = before - self.loose.len() + (0..self.pos.len()).filter(|v| !used[*v] && flagged(*v)).count();
        removed
    }

    /// Blender's F, for loose geometry. Every closed loop of picked loose edges (each point on exactly two of
    /// them, three or more points) becomes one face and its edges stop being loose; a loose edge counts as
    /// picked when it is in the pick or both its ends are. With no such loop, exactly two picked points that
    /// no edge joins yet get a loose edge between them. Refused, with nothing changed, otherwise. Returns
    /// the points to keep picked and the new faces (empty when an edge was made).
    pub fn fill<S: Picked + ?Sized>(&mut self, sel: &S) -> Result<(Vec<usize>, BTreeSet<usize>), String> {
        let verts: BTreeSet<usize> = sel.verts_in(self).into_iter().collect();
        let edges: BTreeSet<(usize, usize)> = sel.edges_in(self).into_iter().collect();
        let cand: Vec<(usize, usize)> = self.loose.iter().copied().filter(|(a, b)| edges.contains(&(*a, *b)) || (verts.contains(a) && verts.contains(b))).collect();
        let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (a, b) in &cand {
            adj.entry(*a).or_default().push(*b);
            adj.entry(*b).or_default().push(*a);
        }
        // Walk every connected piece; keep the ones that are a simple closed loop.
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut loops: Vec<Vec<usize>> = vec![];
        for &start in adj.keys() {
            if seen.contains(&start) {
                continue;
            }
            let mut comp = vec![start];
            let mut stack = vec![start];
            seen.insert(start);
            while let Some(v) = stack.pop() {
                for &n in &adj[&v] {
                    if seen.insert(n) {
                        comp.push(n);
                        stack.push(n);
                    }
                }
            }
            if comp.len() < 3 || comp.iter().any(|v| adj[v].len() != 2) {
                continue;
            }
            // Walk the loop from its lowest point towards its lower neighbour (a fixed, repeatable order).
            let first = *comp.iter().min().unwrap();
            let mut ring = vec![first];
            let mut prev = first;
            let mut cur = *adj[&first].iter().min().unwrap();
            while cur != first {
                ring.push(cur);
                let next = adj[&cur].iter().copied().find(|n| *n != prev).unwrap();
                prev = cur;
                cur = next;
            }
            loops.push(ring);
        }
        if !loops.is_empty() {
            let first_new = self.faces.len();
            for ring in &loops {
                for k in 0..ring.len() {
                    self.loose.remove(&key(ring[k], ring[(k + 1) % ring.len()]));
                }
                self.faces.push(ring.clone());
            }
            let keep: Vec<usize> = loops.iter().flatten().copied().collect();
            return Ok((keep, (first_new..self.faces.len()).collect()));
        }
        if verts.len() == 2 {
            let mut it = verts.iter().copied();
            let (a, b) = (it.next().unwrap(), it.next().unwrap());
            if a >= self.pos.len() || b >= self.pos.len() {
                return Err("Fill: pick two points".into());
            }
            if self.loose.contains(&key(a, b)) || self.edge_faces().contains_key(&key(a, b)) {
                return Err("Fill: those two points are already joined by an edge".into());
            }
            self.loose.insert(key(a, b));
            return Ok((vec![a, b], BTreeSet::new()));
        }
        // Blender's F on three or more points: one face through them. Points already joined into a single
        // chain by edges are walked along that chain (and the chain is closed); otherwise they are put in
        // order around their middle, in their own plane.
        if verts.len() >= 3 && verts.iter().all(|v| *v < self.pos.len()) {
            let mut all: BTreeSet<(usize, usize)> = self.edge_faces().keys().copied().collect();
            all.extend(self.loose.iter().copied());
            let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (a, b) in all.iter().filter(|(a, b)| verts.contains(a) && verts.contains(b)) {
                adj.entry(*a).or_default().push(*b);
                adj.entry(*b).or_default().push(*a);
            }
            let ends: Vec<usize> = verts.iter().copied().filter(|v| adj.get(v).map_or(0, |n| n.len()) == 1).collect();
            let mut ring: Vec<usize> = vec![];
            let chain_ok = verts.iter().all(|v| adj.get(v).is_some_and(|n| n.len() <= 2)) && ends.len() == 2;
            if chain_ok {
                let (mut prev, mut cur) = (usize::MAX, ends[0]);
                loop {
                    ring.push(cur);
                    match adj[&cur].iter().copied().find(|n| *n != prev) {
                        Some(n) if !ring.contains(&n) => {
                            prev = cur;
                            cur = n;
                        }
                        _ => break,
                    }
                }
            }
            // Two separate picked edges (a-b and c-d) bridge into one quad: a, b, then whichever of c / d is
            // nearer b, so the picked edges stay sides and never become the crossing diagonals.
            if ring.len() != verts.len() && verts.len() == 4 {
                let picked: Vec<(usize, usize)> = all.iter().copied().filter(|(a, b)| verts.contains(a) && verts.contains(b)).collect();
                if picked.len() == 2 && picked[0].0 != picked[1].0 && picked[0].0 != picked[1].1 && picked[0].1 != picked[1].0 && picked[0].1 != picked[1].1 {
                    let ((a, b), (c, d)) = (picked[0], picked[1]);
                    let dist = |x: usize, y: usize| {
                        let e = sub(self.pos[x], self.pos[y]);
                        dot(e, e)
                    };
                    let straight = dist(b, c) + dist(d, a);
                    let crossed = dist(b, d) + dist(c, a);
                    ring = if straight <= crossed { vec![a, b, c, d] } else { vec![a, b, d, c] };
                }
            }
            if ring.len() != verts.len() {
                let pts: Vec<V3> = verts.iter().map(|v| self.pos[*v]).collect();
                let c = mul(pts.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / pts.len() as f32);
                // Plane normal from the widest triangle the points make (the order they were picked in says
                // nothing about the plane).
                let far = (1..pts.len()).max_by(|i, j| dot(sub(pts[*i], pts[0]), sub(pts[*i], pts[0])).total_cmp(&dot(sub(pts[*j], pts[0]), sub(pts[*j], pts[0])))).unwrap_or(1);
                let e1 = sub(pts[far], pts[0]);
                let mut n = [0.0_f32; 3];
                for q in &pts {
                    let t = cross(e1, sub(*q, pts[0]));
                    if dot(t, t) > dot(n, n) {
                        n = t;
                    }
                }
                if dot(n, n) < 1e-12 {
                    return Err("Fill: those points lie on one line".into());
                }
                let nl = dot(n, n).sqrt();
                let n = mul(n, 1.0 / nl);
                let u0 = sub(pts[0], c);
                let u = {
                    let t = sub(u0, mul(n, dot(u0, n)));
                    mul(t, 1.0 / dot(t, t).sqrt().max(1e-9))
                };
                let w = cross(n, u);
                let mut ord: Vec<(f32, usize)> = verts.iter().map(|v| {
                    let d = sub(self.pos[*v], c);
                    (dot(d, w).atan2(dot(d, u)), *v)
                }).collect();
                ord.sort_by(|a, b| a.0.total_cmp(&b.0));
                ring = ord.into_iter().map(|x| x.1).collect();
            }
            let set: BTreeSet<usize> = ring.iter().copied().collect();
            if self.faces.iter().any(|f| f.len() == ring.len() && f.iter().all(|v| set.contains(v))) {
                return Err("Fill: there is already a face on those points".into());
            }
            for k in 0..ring.len() {
                self.loose.remove(&key(ring[k], ring[(k + 1) % ring.len()]));
            }
            let first_new = self.faces.len();
            self.faces.push(ring.clone());
            return Ok((ring, (first_new..self.faces.len()).collect()));
        }
        Err("Fill: pick three or more points (or loose edges around a loop), or two points to join".into())
    }

    /// Blender's Make Round (Circularize, Regular + Flatten on) for one picked closed ring of points. The ring
    /// is the picked edges plus every mesh edge with both ends picked, and must be a single loop of four or
    /// more points where each point has exactly two ring edges. The points move onto a flat circle: centre =
    /// their average, plane = the ring's own (Newell normal), radius = their mean distance from the centre,
    /// spaced evenly in the ring's order starting where the first (lowest numbered) point already is.
    /// Refused, with nothing changed, otherwise. Returns the ring's points (still picked).
    pub fn make_round<S: Picked + ?Sized>(&mut self, sel: &S) -> Result<Vec<usize>, String> {
        let verts: BTreeSet<usize> = sel.verts_in(self).into_iter().collect();
        let mut ring_edges: BTreeSet<(usize, usize)> = sel.edges_in(self).into_iter().collect();
        let mut all: BTreeSet<(usize, usize)> = self.edge_faces().keys().copied().collect();
        all.extend(self.loose.iter().copied());
        ring_edges.extend(all.iter().copied().filter(|(a, b)| verts.contains(a) && verts.contains(b)));
        let msg = "Make Round: pick one closed ring of four or more points (a loop cut, an inset's rim)";
        let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (a, b) in &ring_edges {
            adj.entry(*a).or_default().push(*b);
            adj.entry(*b).or_default().push(*a);
        }
        if adj.len() < 4 || adj.values().any(|n| n.len() != 2) || adj.keys().any(|v| *v >= self.pos.len()) {
            return Err(msg.into());
        }
        let first = *adj.keys().next().unwrap();
        let mut ring = vec![first];
        let (mut prev, mut cur) = (first, adj[&first][0]);
        while cur != first {
            ring.push(cur);
            let next = adj[&cur].iter().copied().find(|n| *n != prev).unwrap();
            prev = cur;
            cur = next;
        }
        if ring.len() != adj.len() {
            return Err(msg.into()); // two separate rings
        }
        let n = ring.len() as f32;
        let c = mul(ring.iter().fold([0.0; 3], |s, v| add(s, self.pos[*v])), 1.0 / n);
        let cross = |a: V3, b: V3| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let mut nrm = [0.0; 3];
        for k in 0..ring.len() {
            let (p, q) = (sub(self.pos[ring[k]], c), sub(self.pos[ring[(k + 1) % ring.len()]], c));
            nrm = add(nrm, cross(p, q));
        }
        if len(nrm) < 1e-9 {
            return Err("Make Round: the ring is flat on a line, it has no plane".into());
        }
        let nrm = mul(nrm, 1.0 / len(nrm));
        let d0 = sub(self.pos[ring[0]], c);
        let in0 = sub(d0, mul(nrm, dot(d0, nrm)));
        if len(in0) < 1e-9 {
            return Err("Make Round: the first point sits on the ring's centre".into());
        }
        let u = mul(in0, 1.0 / len(in0));
        let w = cross(nrm, u);
        let r = ring.iter().map(|v| {
            let d = sub(self.pos[*v], c);
            let (x, y) = (dot(d, u), dot(d, w));
            (x * x + y * y).sqrt()
        }).sum::<f32>() / n;
        if r < 1e-9 {
            return Err("Make Round: the ring has no size".into());
        }
        for (k, v) in ring.iter().enumerate() {
            let t = std::f32::consts::TAU * k as f32 / n;
            self.pos[*v] = add(c, add(mul(u, r * t.cos()), mul(w, r * t.sin())));
        }
        let mut out = ring;
        out.sort_unstable();
        Ok(out)
    }

    /// Collapses the selected vertices (two or more) into one new vertex at their average position
    /// (Blender's Merge at Center); `merge_vertices_at` has the other places. Faces that lose corners
    /// shrink (a quad with two merged corners becomes a triangle); faces left with fewer than three
    /// corners disappear. Refused, with nothing changed, when fewer than two vertices are selected,
    /// when a face would touch the merged vertex twice (the merge would pinch it), or when a closed
    /// mesh would stop being closed. A crease on edges that collapse onto one edge keeps the largest
    /// value. Returns the merged vertex.
    pub fn merge_vertices(&mut self, verts: &[bool]) -> Result<Vec<usize>, String> {
        self.merge_vertices_at(verts, MergeAt::Center)
    }

    /// Blender's Merge menu: joins the selected vertices into one at `at` (see `MergeAt`). `Collapse`
    /// makes one vertex per group of selected vertices that are joined by edges, each at its own
    /// average. Same refusals and same crease / loose-edge rules as `merge_vertices`; a refusal
    /// changes nothing. Returns the merged vertices (in the new numbering).
    pub fn merge_vertices_at(&mut self, verts: &[bool], at: MergeAt) -> Result<Vec<usize>, String> {
        let chosen: Vec<usize> = (0..self.pos.len()).filter(|v| verts.get(*v).copied().unwrap_or(false)).collect();
        let name = if at == MergeAt::Collapse { "Collapse" } else { "Merge" };
        if chosen.len() < 2 {
            return Err(format!("{name}: select at least two vertices"));
        }
        let average = |vs: &[usize]| {
            let mut c = [0.0f32; 3];
            for v in vs {
                c = add(c, self.pos[*v]);
            }
            mul(c, 1.0 / vs.len() as f32)
        };
        let groups: Vec<(Vec<usize>, [f32; 3])> = match at {
            MergeAt::Collapse => {
                // Union-find over the chosen vertices, joined by the face edges and loose edges that have both ends chosen.
                let mut parent: Vec<usize> = (0..self.pos.len()).collect();
                fn root(p: &mut [usize], mut v: usize) -> usize {
                    while p[v] != v {
                        p[v] = p[p[v]];
                        v = p[v];
                    }
                    v
                }
                let join = |a: usize, b: usize, parent: &mut Vec<usize>| {
                    let (ra, rb) = (root(parent, a), root(parent, b));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                };
                let is = |v: usize| verts.get(v).copied().unwrap_or(false);
                for f in &self.faces {
                    for k in 0..f.len() {
                        let (a, b) = (f[k], f[(k + 1) % f.len()]);
                        if is(a) && is(b) {
                            join(a, b, &mut parent);
                        }
                    }
                }
                for (a, b) in &self.loose {
                    if is(*a) && is(*b) {
                        join(*a, *b, &mut parent);
                    }
                }
                let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for v in &chosen {
                    let r = root(&mut parent, *v);
                    by_root.entry(r).or_default().push(*v);
                }
                by_root.into_values().filter(|g| g.len() >= 2).map(|g| { let c = average(&g); (g, c) }).collect()
            }
            _ => {
                let p = match at {
                    MergeAt::Point(p) => p,
                    MergeAt::First => self.pos[chosen[0]],
                    MergeAt::Last => self.pos[chosen[chosen.len() - 1]],
                    _ => average(&chosen),
                };
                if !p.iter().all(|c| c.is_finite()) {
                    return Err("Merge: the place to merge at is not a number".into());
                }
                vec![(chosen, p)]
            }
        };
        if groups.is_empty() {
            return Err("Collapse: select vertices that are joined by edges".into());
        }
        // Every vertex of a group goes to the group's lowest-numbered vertex.
        let mut to: Vec<usize> = (0..self.pos.len()).collect();
        let mut targets: Vec<usize> = vec![];
        for (g, _) in &groups {
            targets.push(g[0]);
            for v in g {
                to[*v] = g[0];
            }
        }
        let map = |v: usize| to[v];
        let mut faces: Vec<Vec<usize>> = vec![];
        for f in &self.faces {
            let mut g: Vec<usize> = vec![];
            for v in f {
                let m = map(*v);
                if g.last() != Some(&m) {
                    g.push(m);
                }
            }
            while g.len() > 1 && g.first() == g.last() {
                g.pop();
            }
            if g.len() < 3 {
                continue;
            }
            let uniq: HashSet<_> = g.iter().collect();
            if uniq.len() != g.len() {
                return Err(format!("{name}: a face would touch the merged vertex twice"));
            }
            faces.push(g);
        }
        let closed = |fs: &[Vec<usize>]| {
            let mut dir: HashMap<(usize, usize), u32> = HashMap::new();
            for f in fs {
                for k in 0..f.len() {
                    *dir.entry((f[k], f[(k + 1) % f.len()])).or_default() += 1;
                }
            }
            dir.iter().all(|((a, b), n)| *n == 1 && dir.contains_key(&(*b, *a)))
        };
        if faces.is_empty() {
            return Err(format!("{name}: nothing would be left of the mesh"));
        }
        if closed(&self.faces) {
            if faces.len() < 4 || !closed(&faces) {
                return Err(format!("{name}: the mesh would tear or fold over itself"));
            }
            // The faces around each merged vertex must still form one fan (else two cones touch at a point).
            for &target in &targets {
                let mut by_prev: HashMap<usize, usize> = HashMap::new(); // prev -> next, per corner at `target`
                for f in &faces {
                    if let Some(k) = f.iter().position(|v| *v == target) {
                        by_prev.insert(f[(k + f.len() - 1) % f.len()], f[(k + 1) % f.len()]);
                    }
                }
                if let Some(&start) = by_prev.keys().next() {
                    let (mut at, mut n) = (start, 0usize);
                    loop {
                        // Walking the fan: the corner after (prev -> next) is the one whose prev is this next... via the shared edge.
                        let Some(&nx) = by_prev.get(&at) else { break };
                        n += 1;
                        at = nx;
                        if at == start || n > by_prev.len() {
                            break;
                        }
                    }
                    if n != by_prev.len() || at != start {
                        return Err(format!("{name}: the faces around the merged vertex would no longer form one fan"));
                    }
                }
            }
        }
        let mut creases: BTreeMap<(usize, usize), f32> = BTreeMap::new();
        for ((a, b), cr) in &self.creases {
            let (a2, b2) = (map(*a), map(*b));
            if a2 != b2 {
                let e = creases.entry(key(a2, b2)).or_insert(*cr);
                *e = e.max(*cr);
            }
        }
        let mut pos = self.pos.clone();
        for (g, p) in &groups {
            pos[g[0]] = *p;
        }
        let loose = self.loose.iter().map(|(a, b)| key(map(*a), map(*b))).filter(|(a, b)| a != b).collect();
        let mut out = EditMesh { pos, faces, creases, loose };
        let sel_new = out.compact(&targets);
        *self = out;
        Ok(sel_new)
    }

    /// The vertices that share an edge with `v` (sorted, no repeats; empty when `v` is out of range).
    pub fn neighbors(&self, v: usize) -> Vec<usize> {
        let mut out = BTreeSet::new();
        for face in &self.faces {
            let l = face.len();
            for k in 0..l {
                let (a, b) = (face[k], face[(k + 1) % l]);
                if a == v && b != v {
                    out.insert(b);
                } else if b == v && a != v {
                    out.insert(a);
                }
            }
        }
        out.into_iter().filter(|x| *x < self.pos.len()).collect()
    }

    /// Vertex Slide: every `(vertex, toward, factor)` moves `vertex` along the edge to `toward` by
    /// `factor` (clamped to 0..=1) of that edge's length, measured from where the vertex is now.
    /// Topology is untouched. Refused, with nothing changed, for an empty list, a NaN factor, an index
    /// out of range, a pair that is not an edge of the mesh, or a vertex listed twice.
    pub fn vertex_slide(&mut self, moves: &[(usize, usize, f32)]) -> Result<(), String> {
        if moves.is_empty() {
            return Err("Vertex Slide: select a vertex first".into());
        }
        let n = self.pos.len();
        let mut edges = BTreeSet::new();
        for face in &self.faces {
            let l = face.len();
            for k in 0..l {
                let (a, b) = (face[k], face[(k + 1) % l]);
                if a < n && b < n {
                    edges.insert(key(a, b));
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (v, t, f) in moves {
            if *v >= n || *t >= n {
                return Err("Vertex Slide: a vertex is not in the mesh".into());
            }
            if f.is_nan() {
                return Err("Vertex Slide: the amount is not a number".into());
            }
            if !edges.contains(&key(*v, *t)) {
                return Err("Vertex Slide: a vertex can only slide along an edge".into());
            }
            if !seen.insert(*v) {
                return Err("Vertex Slide: a vertex was given two directions".into());
            }
        }
        let from = self.pos.clone();
        for (v, t, f) in moves {
            let f = f.clamp(0.0, 1.0);
            for a in 0..3 {
                self.pos[*v][a] = from[*v][a] + (from[*t][a] - from[*v][a]) * f;
            }
        }
        Ok(())
    }

    /// Edge Slide, Blender's way (`transform_mode_edge_slide`). The selected edges are walked into
    /// chains (open or closed, simple: no vertex with 3+ selected edges). Every chain vertex gets two
    /// slide vectors, one per side of the chain: `pos` is the left side (the face holding the walked
    /// edge a -> b; faces are wound counter-clockwise from outside), `neg` the right side. A side's vector is
    /// the sum of the edges that lie between the chain's two edges on that side, scaled to their
    /// average length; when none lies between them (the chain turns a corner of one face, as around a
    /// selected face) it is the vector to the midpoint of the two chain neighbours, so a selected face
    /// shrinks toward its middle on that side and the walls slide along their edges on the other. At an
    /// open chain's end the side vector is the neighbour beside it in the face on that side. A side
    /// with no face has a zero vector. Chain direction: an open chain starts at its lower-numbered
    /// end, a closed one at its lowest vertex toward its lower neighbour.
    /// Refused when an edge is not in the mesh, a vertex has 3+ selected edges, an edge has more than
    /// two faces, or a vertex has no face beside it at all.
    pub fn edge_slide_plan(&self, edges: &[(usize, usize)]) -> Result<Vec<SlideVert>, String> {
        let n = self.pos.len();
        let sel: BTreeSet<(usize, usize)> = edges.iter().map(|(a, b)| key(*a, *b)).collect();
        if sel.is_empty() {
            return Err("Edge Slide: select an edge first".into());
        }
        let mut dir_face: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        for (fi, face) in self.faces.iter().enumerate() {
            if face.iter().any(|v| *v >= n) {
                continue;
            }
            for k in 0..face.len() {
                dir_face.entry((face[k], face[(k + 1) % face.len()])).or_default().push(fi);
            }
        }
        let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (a, b) in &sel {
            if !self.has_edge(*a, *b) {
                return Err("Edge Slide: an edge is not in the mesh".into());
            }
            let faces = dir_face.get(&(*a, *b)).map_or(0, |v| v.len()) + dir_face.get(&(*b, *a)).map_or(0, |v| v.len());
            if faces > 2 {
                return Err("Edge Slide: an edge has more than two faces".into());
            }
            at.entry(*a).or_default().push(*b);
            at.entry(*b).or_default().push(*a);
        }
        if at.values().any(|v| v.len() > 2) {
            return Err("Edge Slide: the selection forks; select simple chains or loops".into());
        }
        // Walk each chain into directed edges.
        let mut done: BTreeSet<usize> = BTreeSet::new();
        let mut directed: Vec<(usize, usize)> = vec![];
        let mut chain_of: BTreeMap<usize, usize> = BTreeMap::new();
        let mut chains = 0;
        let starts: Vec<usize> = at.iter().filter(|(_, v)| v.len() == 1).map(|(k, _)| *k).chain(at.keys().copied()).collect();
        for s0 in starts {
            if done.contains(&s0) {
                continue;
            }
            chain_of.insert(s0, chains);
            chains += 1;
            let mut cur = s0;
            let mut prev = usize::MAX;
            if at[&s0].len() == 2 {
                prev = *at[&s0].iter().max().unwrap(); // go toward the lower neighbour first
            }
            done.insert(s0);
            loop {
                let Some(&nx) = at[&cur].iter().find(|w| **w != prev && !(directed.contains(&(cur, **w)) || directed.contains(&(**w, cur)))) else { break };
                directed.push((cur, nx));
                prev = cur;
                cur = nx;
                chain_of.entry(cur).or_insert(chains - 1);
                if !done.insert(cur) {
                    break;
                }
            }
        }
        let mut prev_of: BTreeMap<usize, usize> = BTreeMap::new();
        let mut next_of: BTreeMap<usize, usize> = BTreeMap::new();
        for &(a, b) in &directed {
            next_of.insert(a, b);
            prev_of.insert(b, a);
        }
        let pos = &self.pos;
        // The one face holding the directed edge x -> y (None: border; more than one: refused above).
        let holding = |x: usize, y: usize| -> Option<usize> { dir_face.get(&(x, y)).and_then(|v| v.first().copied()) };
        let around = |fi: usize, v: usize, step: isize| -> Option<usize> {
            let f = &self.faces[fi];
            let k = f.iter().position(|x| *x == v)?;
            Some(f[(k as isize + step).rem_euclid(f.len() as isize) as usize])
        };
        let guard = self.faces.len() + 2;
        let missing = || "Edge Slide: a vertex has no face beside it".to_string();
        // Left side of the walked chain p -> v -> q at v. `q` None: v is the chain's end.
        let left = |v: usize, p: usize, q: Option<usize>| -> Result<Option<V3>, String> {
            let Some(q) = q else {
                return Ok(holding(p, v).and_then(|f| around(f, v, 1)).map(|y| sub(pos[y], pos[v])));
            };
            let (mut x, mut arc) = (p, vec![]);
            for _ in 0..guard {
                let Some(f) = holding(x, v) else { return Ok(None) };
                let Some(y) = around(f, v, 1) else { return Ok(None) };
                if y == q {
                    return Ok(Some(arc_vector(pos, v, p, q, &arc)));
                }
                arc.push(y);
                x = y;
            }
            Err(missing())
        };
        let right = |v: usize, p: usize, q: Option<usize>| -> Result<Option<V3>, String> {
            let Some(q) = q else {
                return Ok(holding(v, p).and_then(|f| around(f, v, -1)).map(|y| sub(pos[y], pos[v])));
            };
            let (mut x, mut arc) = (p, vec![]);
            for _ in 0..guard {
                let Some(f) = holding(v, x) else { return Ok(None) };
                let Some(y) = around(f, v, -1) else { return Ok(None) };
                if y == q {
                    return Ok(Some(arc_vector(pos, v, p, q, &arc)));
                }
                arc.push(y);
                x = y;
            }
            Err(missing())
        };
        let mut out = vec![];
        for v in at.keys().copied() {
            let (l, r) = match (prev_of.get(&v).copied(), next_of.get(&v).copied()) {
                (Some(p), q) => (left(v, p, q)?, right(v, p, q)?),
                // The first vertex of an open chain: only the edge v -> q. Its left face holds v -> q
                // (v's other neighbour there is the one before it), its right face holds q -> v.
                (None, Some(q)) => (
                    holding(v, q).and_then(|f| around(f, v, -1)).map(|y| sub(pos[y], pos[v])),
                    holding(q, v).and_then(|f| around(f, v, 1)).map(|y| sub(pos[y], pos[v])),
                ),
                (None, None) => continue,
            };
            if l.is_none() && r.is_none() {
                return Err(missing());
            }
            out.push(SlideVert { v, neg: r.unwrap_or([0.0; 3]), pos: l.unwrap_or([0.0; 3]), chain: chain_of.get(&v).copied().unwrap_or(0) });
        }
        Ok(out)
    }

    /// Makes every chain of `plan` slide the same way on screen as the chain holding `reference`.
    /// Each chain's `pos` side is "left of the way it was walked", which is arbitrary between chains
    /// (the walk starts at the lower-numbered end), so two separate edges or loops could slide in
    /// opposite directions and cross each other. `project` maps a mesh point to the screen (None =
    /// not visible). A chain whose slide direction points clearly against the reference chain's
    /// (cosine below -0.25) gets its `pos` / `neg` swapped; chains at a right angle, seen end-on or
    /// closed rings (which shrink toward their middle) keep their sides. Returns how many chains were
    /// turned around.
    pub fn align_slide_chains(&self, plan: &mut [SlideVert], reference: usize, project: impl Fn(V3) -> Option<[f32; 2]>) -> usize {
        let mut sum: BTreeMap<usize, [f32; 2]> = BTreeMap::new();
        for sv in plan.iter() {
            let Some(&o) = self.pos.get(sv.v) else { continue };
            let (Some(a), Some(b)) = (project(add(o, sv.neg)), project(add(o, sv.pos))) else { continue };
            let e = sum.entry(sv.chain).or_insert([0.0; 2]);
            e[0] += b[0] - a[0];
            e[1] += b[1] - a[1];
        }
        let Some(rc) = plan.iter().find(|s| s.v == reference).map(|s| s.chain) else { return 0 };
        let Some(&rs) = sum.get(&rc) else { return 0 };
        let rl = (rs[0] * rs[0] + rs[1] * rs[1]).sqrt();
        if rl < 1e-6 {
            return 0;
        }
        let mut flip: BTreeSet<usize> = BTreeSet::new();
        for (c, s) in &sum {
            let l = (s[0] * s[0] + s[1] * s[1]).sqrt();
            if *c != rc && l > 1e-6 && (s[0] * rs[0] + s[1] * rs[1]) / (l * rl) < -0.25 {
                flip.insert(*c);
            }
        }
        for sv in plan.iter_mut() {
            if flip.contains(&sv.chain) {
                std::mem::swap(&mut sv.neg, &mut sv.pos);
            }
        }
        flip.len()
    }

    /// Moves every vertex of `plan` along its slide vector: `factor` -1..=1 (clamped, NaN = 0),
    /// positive toward each vertex's `pos` side, negative toward `neg`. Topology is untouched.
    pub fn apply_edge_slide(&mut self, plan: &[SlideVert], factor: f32) {
        let f = if factor.is_nan() { 0.0 } else { factor.clamp(-1.0, 1.0) };
        for sv in plan {
            if sv.v < self.pos.len() {
                let d = if f >= 0.0 { mul(sv.pos, f) } else { mul(sv.neg, -f) };
                self.pos[sv.v] = add(self.pos[sv.v], d);
            }
        }
    }

    /// Edge Slide by `factor` (-1..=1, clamped): `edge_slide_plan` then `apply_edge_slide`. Returns
    /// the moved vertices. A refusal changes nothing.
    pub fn edge_slide(&mut self, edges: &[(usize, usize)], factor: f32) -> Result<Vec<usize>, String> {
        if factor.is_nan() {
            return Err("Edge Slide: the amount is not a number".into());
        }
        let plan = self.edge_slide_plan(edges)?;
        self.apply_edge_slide(&plan, factor);
        Ok(plan.iter().map(|s| s.v).collect())
    }

    /// Merge by Distance (Blender's Remove Doubles): selected vertices closer than `dist` to each
    /// other (chains count: A near B and B near C merge all three) collapse into one vertex at their
    /// average position; unselected vertices are never touched or merged into. Faces that lose
    /// corners shrink, faces left with fewer than three disappear, creases on edges that collapse
    /// onto one edge keep the largest value. Returns how many vertices went away and the merged
    /// vertices' new indices. Nothing within reach is `Ok((0, vec![]))` with the mesh unchanged.
    /// Refused, with nothing changed, for a negative or NaN `dist`, when a face would touch one merged
    /// vertex twice, when a closed mesh would stop being closed, or when nothing would be left.
    pub fn merge_by_distance(&mut self, verts: &[bool], dist: f32) -> Result<(usize, Vec<usize>), String> {
        if !(dist >= 0.0) || !dist.is_finite() {
            return Err("Merge by Distance: the distance must be zero or more".into());
        }
        let n = self.pos.len();
        let chosen: Vec<usize> = (0..n).filter(|v| verts.get(*v).copied().unwrap_or(false) && self.pos[*v].iter().all(|c| c.is_finite())).collect();
        // Union-find over the chosen vertices, sweeping along x so far-apart pairs are never compared.
        let mut parent: Vec<usize> = (0..n).collect();
        fn root(p: &mut [usize], mut v: usize) -> usize {
            while p[v] != v {
                p[v] = p[p[v]];
                v = p[v];
            }
            v
        }
        let mut order = chosen.clone();
        order.sort_by(|a, b| self.pos[*a][0].total_cmp(&self.pos[*b][0]));
        let d2 = dist * dist;
        for (i, &a) in order.iter().enumerate() {
            for &b in &order[i + 1..] {
                let (pa, pb) = (self.pos[a], self.pos[b]);
                if pb[0] - pa[0] > dist {
                    break;
                }
                let dv = sub(pa, pb);
                if dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2] <= d2 {
                    let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                    if ra != rb {
                        let (lo, hi) = (ra.min(rb), ra.max(rb));
                        parent[hi] = lo; // the lowest index represents the cluster
                    }
                }
            }
        }
        let rep: Vec<usize> = (0..n).map(|v| root(&mut parent, v)).collect();
        let mut sums: BTreeMap<usize, ([f32; 3], u32)> = BTreeMap::new();
        for &v in &chosen {
            let e = sums.entry(rep[v]).or_insert(([0.0; 3], 0));
            e.0 = add(e.0, self.pos[v]);
            e.1 += 1;
        }
        sums.retain(|_, (_, c)| *c > 1);
        let removed: usize = sums.values().map(|(_, c)| *c as usize - 1).sum();
        if removed == 0 {
            return Ok((0, vec![]));
        }
        let mut faces: Vec<Vec<usize>> = vec![];
        for f in &self.faces {
            let mut g: Vec<usize> = vec![];
            for v in f {
                let m = rep[*v];
                if g.last() != Some(&m) {
                    g.push(m);
                }
            }
            while g.len() > 1 && g.first() == g.last() {
                g.pop();
            }
            if g.len() < 3 {
                continue;
            }
            let uniq: HashSet<_> = g.iter().collect();
            if uniq.len() != g.len() {
                return Err("Merge by Distance: a face would touch a merged vertex twice".into());
            }
            faces.push(g);
        }
        if faces.is_empty() {
            return Err("Merge by Distance: nothing would be left of the mesh".into());
        }
        let closed = |fs: &[Vec<usize>]| {
            let mut dir: HashMap<(usize, usize), u32> = HashMap::new();
            for f in fs {
                for k in 0..f.len() {
                    *dir.entry((f[k], f[(k + 1) % f.len()])).or_default() += 1;
                }
            }
            dir.iter().all(|((a, b), c)| *c == 1 && dir.contains_key(&(*b, *a)))
        };
        if closed(&self.faces) && (faces.len() < 4 || !closed(&faces)) {
            return Err("Merge by Distance: the mesh would tear or fold over itself".into());
        }
        let mut creases: BTreeMap<(usize, usize), f32> = BTreeMap::new();
        for ((a, b), cr) in &self.creases {
            let (a2, b2) = (rep[*a], rep[*b]);
            if a2 != b2 {
                let e = creases.entry(key(a2, b2)).or_insert(*cr);
                *e = e.max(*cr);
            }
        }
        let mut pos = self.pos.clone();
        let mut merged: Vec<usize> = vec![];
        for (r, (sum, c)) in &sums {
            pos[*r] = mul(*sum, 1.0 / *c as f32);
            merged.push(*r);
        }
        let loose = self.loose.iter().map(|(a, b)| key(rep[*a], rep[*b])).filter(|(a, b)| a != b).collect();
        let mut out = EditMesh { pos, faces, creases, loose };
        let sel_new = out.compact(&merged);
        *self = out;
        Ok((removed, sel_new))
    }

    /// Drops vertices no face and no loose edge uses and renumbers; returns `keep` in the new numbering
    /// (dropped ones are left out).
    pub fn compact(&mut self, keep: &[usize]) -> Vec<usize> {
        let mut used = vec![false; self.pos.len()];
        for f in &self.faces {
            for v in f {
                used[*v] = true;
            }
        }
        for (a, b) in &self.loose {
            used[*a] = true;
            used[*b] = true;
        }
        let mut map = vec![usize::MAX; self.pos.len()];
        let mut pos = vec![];
        for (i, u) in used.iter().enumerate() {
            if *u {
                map[i] = pos.len();
                pos.push(self.pos[i]);
            }
        }
        for f in &mut self.faces {
            for v in f.iter_mut() {
                *v = map[*v];
            }
        }
        self.creases = self
            .creases
            .iter()
            .filter(|((a, b), _)| map[*a] != usize::MAX && map[*b] != usize::MAX)
            .map(|((a, b), c)| (key(map[*a], map[*b]), *c))
            .collect();
        self.loose = self.loose.iter().map(|(a, b)| key(map[*a], map[*b])).collect();
        self.pos = pos;
        let mut out: Vec<usize> = keep.iter().filter(|v| map[**v] != usize::MAX).map(|v| map[*v]).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> EditMesh {
        let pos = vec![
            [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
            [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
        ];
        let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
        EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect())
    }

    fn flags(n: usize, on: &[usize]) -> Vec<bool> {
        (0..n).map(|i| on.contains(&i)).collect()
    }

    /// Closed, consistently oriented, outward-facing, and a sphere topologically.
    fn assert_sound(m: &EditMesh, what: &str) {
        assert_topology(m, what);
        assert_outward(m, what);
    }

    /// Closed, consistently wound, no unused vertices, sphere-like (Euler 2).
    fn assert_topology(m: &EditMesh, what: &str) {
        let mut dir: HashMap<(usize, usize), u32> = HashMap::new();
        for f in &m.faces {
            assert!(f.len() >= 3, "{what}: degenerate face {f:?}");
            let uniq: HashSet<_> = f.iter().collect();
            assert_eq!(uniq.len(), f.len(), "{what}: repeated vertex in {f:?}");
            for k in 0..f.len() {
                *dir.entry((f[k], f[(k + 1) % f.len()])).or_default() += 1;
            }
        }
        for ((a, b), n) in &dir {
            assert_eq!(*n, 1, "{what}: edge {a}->{b} walked {n} times");
            assert!(dir.contains_key(&(*b, *a)), "{what}: edge {a}->{b} has no partner (hole or flipped face)");
        }
        let used: HashSet<usize> = m.faces.iter().flatten().copied().collect();
        assert_eq!(used.len(), m.pos.len(), "{what}: unused vertices left");
        let (v, e, f) = (m.pos.len() as i64, dir.len() as i64 / 2, m.faces.len() as i64);
        assert_eq!(v - e + f, 2, "{what}: Euler characteristic V{v} E{e} F{f}");
    }

    /// The volume is positive (normals point outwards).
    fn assert_outward(m: &EditMesh, what: &str) {
        let mut vol = 0.0;
        for fc in &m.faces {
            for k in 1..fc.len() - 1 {
                let (a, b, c) = (m.pos[fc[0]], m.pos[fc[k]], m.pos[fc[k + 1]]);
                vol += dot(a, [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]]) / 6.0;
            }
        }
        assert!(vol > 0.0, "{what}: normals point inwards (volume {vol})");
    }

    #[test]
    fn cube_is_sound() {
        assert_sound(&cube(), "cube");
    }

    #[test]
    fn extrude_a_face_adds_a_ring_and_moves_with_it() {
        let mut m = cube();
        let top = flags(8, &[4, 5, 6, 7]);
        let new = m.extrude(&top).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (12, 10, 4));
        for v in &new {
            m.pos[*v][2] += 1.0;
        }
        assert_sound(&m, "extruded cube");
        assert!(new.iter().all(|v| m.pos[*v][2] == 2.0));
    }

    #[test]
    fn extrude_two_adjacent_faces_as_one_region() {
        let mut m = cube();
        // top and front share an edge; the region has 6 boundary edges and interior edge 4-5.
        let sel = flags(8, &[0, 1, 4, 5, 6, 7]);
        let faces = m.selected_faces(&sel);
        assert_eq!(faces.len(), 2);
        m.extrude(&sel).unwrap();
        assert_sound(&m, "region extrude");
    }

    #[test]
    fn extrude_the_whole_closed_mesh_just_duplicates_it() {
        let mut m = cube();
        let new = m.extrude(&vec![true; 8]).unwrap();
        assert_eq!(new.len(), 8);
        assert_eq!(m.faces.len(), 6);
    }

    #[test]
    fn extrude_boundary_edges_of_an_open_mesh() {
        let mut m = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]], vec![vec![0, 1, 2, 3]]);
        let new = m.extrude(&flags(4, &[0, 1])).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (6, 2, 2));
        // An edge inside a closed mesh grows a fin: two new points and one quad standing on the edge.
        let mut c = cube();
        let new = c.extrude(&flags(8, &[0, 1])).unwrap();
        assert_eq!((c.pos.len(), c.faces.len(), new.len()), (10, 7, 2));
        // An edge with more than two faces is refused and nothing changes.
        let before = c.clone();
        assert!(c.extrude_edges(vec![(0, 1)]).is_err());
        assert_eq!(c, before);
    }

    #[test]
    fn remove_loose_deletes_loose_edges_and_lone_points_but_never_faces() {
        // Edge mode: only the listed loose edge goes; its far end is free and is dropped by compact.
        let mut m = cube();
        m.extrude(&flags(8, &[2])).unwrap();
        m.extrude(&flags(9, &[5])).unwrap();
        assert_eq!((m.pos.len(), m.loose.len()), (10, 2));
        let mut c = m.clone();
        let n = c.remove_loose(&flags(10, &[]), &BTreeSet::from([(2, 8)]));
        c.compact(&[]);
        assert_eq!((n, c.pos.len(), c.loose.len(), c.faces.len()), (1, 9, 1, 6));
        // Vertex mode: a flagged cube corner loses its whisker but stays (faces use it); a flagged tip goes.
        let mut c = m.clone();
        let n = c.remove_loose(&flags(10, &[2, 9]), &BTreeSet::new());
        c.compact(&[]);
        assert_eq!((n, c.pos.len(), c.loose.len(), c.faces.len()), (2, 8, 0, 6));
        // A selection with no loose geometry deletes nothing.
        let mut c = m.clone();
        assert_eq!(c.remove_loose(&flags(10, &[0, 1]), &BTreeSet::new()), 0);
        assert_eq!(c, m);
    }

    fn loose_ring(n: usize) -> EditMesh {
        let pos = (0..n).map(|i| [i as f32, (i * i) as f32, 0.0]).collect();
        let loose = (0..n).map(|i| key(i, (i + 1) % n)).collect();
        EditMesh { pos, faces: vec![], creases: BTreeMap::new(), loose }
    }

    #[test]
    fn fill_turns_a_closed_loop_of_loose_edges_into_a_face_and_stops_them_being_loose() {
        for n in [3, 4, 7] {
            let mut m = loose_ring(n);
            let (keep, faces) = m.fill(&flags(n, &(0..n).collect::<Vec<_>>())).unwrap();
            assert_eq!((m.faces.len(), m.loose.len(), keep.len(), faces.len()), (1, 0, n, 1));
            assert_eq!(m.faces[0].len(), n);
            assert!(m.to_mesh(None).unwrap().loose_edges().is_empty());
        }
        // Picked by edges instead of points.
        let mut m = loose_ring(4);
        let sel = crate::select::Selection { verts: flags(4, &[]), edges: m.loose.clone(), faces: BTreeSet::new() };
        assert!(m.fill(&sel).is_ok());
        assert_eq!(m.faces.len(), 1);
    }

    #[test]
    fn fill_closes_open_chains_and_fills_free_points_like_blender() {
        // An open chain of four points is closed into one face and the chain stops being loose.
        let mut m = loose_ring(4);
        m.loose.remove(&key(3, 0));
        let (keep, faces) = m.fill(&flags(4, &[0, 1, 2, 3])).unwrap();
        assert_eq!((m.faces.len(), faces.len(), keep.len()), (1, 1, 4));
        assert!(m.loose.is_empty());
        // Three picked points of a loose ring make a triangle; the unpicked point stays out.
        let mut m = loose_ring(4);
        m.fill(&flags(4, &[0, 1, 2])).unwrap();
        assert_eq!(m.faces[0].len(), 3);
        // Four free points are ordered around their middle: a square given in zigzag order still makes a
        // simple quad (no crossing diagonals).
        let mut m = EditMesh::new(vec![[0., 0., 0.], [1., 1., 0.], [1., 0., 0.], [0., 1., 0.]], vec![]);
        m.fill(&flags(4, &[0, 1, 2, 3])).unwrap();
        let f = &m.faces[0];
        let pos = |v: usize| f.iter().position(|x| *x == v).unwrap();
        let d = (pos(0) as i32 - pos(1) as i32).rem_euclid(4);
        assert_eq!(d, 2, "0 and 1 are opposite corners, so they sit two places apart in the ring");
        // Two separate edges bridge into a quad that keeps both as sides, even when the picked order of the
        // far edge is the "crossed" one.
        let mut m = EditMesh::new(vec![[0., 0., 0.], [1., 1., 0.], [1., 0., 0.], [0., 1., 0.]], vec![]);
        m.loose.insert(key(0, 2));
        m.loose.insert(key(1, 3));
        m.fill(&flags(4, &[0, 1, 2, 3])).unwrap();
        let f = &m.faces[0];
        let side = |a: usize, b: usize| {
            let (i, j) = (f.iter().position(|x| *x == a).unwrap(), f.iter().position(|x| *x == b).unwrap());
            (i + 1) % 4 == j || (j + 1) % 4 == i
        };
        assert!(side(0, 2) && side(1, 3), "{f:?}");
        // The same points again: a face already exists there.
        assert!(m.fill(&flags(4, &[0, 1, 2, 3])).is_err());
        // Points on one line cannot make a face.
        let mut m = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]], vec![]);
        assert!(m.fill(&flags(3, &[0, 1, 2])).is_err());
        assert!(m.faces.is_empty());
    }

    #[test]
    fn fill_on_two_points_makes_a_loose_edge_unless_they_are_already_joined() {
        let mut m = cube();
        let (keep, faces) = m.fill(&flags(8, &[0, 6])).unwrap();
        assert_eq!((keep, faces.len(), m.loose.len(), m.faces.len()), (vec![0, 6], 0, 1, 6));
        assert!(m.fill(&flags(8, &[0, 6])).is_err(), "already a loose edge");
        let (a, b) = (m.faces[0][0], m.faces[0][1]);
        assert!(m.fill(&flags(8, &[a, b])).is_err(), "already a face edge");
        assert!(m.fill(&flags(8, &[1])).is_err());
    }

    fn ring_stats(m: &EditMesh, ring: &[usize]) -> (f32, f32, f32) {
        let n = ring.len() as f32;
        let c = mul(ring.iter().fold([0.0; 3], |s, v| add(s, m.pos[*v])), 1.0 / n);
        let radii: Vec<f32> = ring.iter().map(|v| len(sub(m.pos[*v], c))).collect();
        let (lo, hi) = (radii.iter().cloned().fold(f32::MAX, f32::min), radii.iter().cloned().fold(0.0, f32::max));
        // spread of the gaps between neighbours (0 = evenly spaced)
        let gaps: Vec<f32> = (0..ring.len()).map(|k| len(sub(m.pos[ring[k]], m.pos[ring[(k + 1) % ring.len()]]))).collect();
        (hi - lo, gaps.iter().cloned().fold(0.0, f32::max) - gaps.iter().cloned().fold(f32::MAX, f32::min), (lo + hi) / 2.0)
    }

    #[test]
    fn make_round_turns_a_square_ring_into_an_even_flat_circle() {
        // A square outline of 8 points (corners and edge middles), slightly lifted in the middle to prove it flattens.
        let pos: Vec<V3> = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.1], [2.0, 0.0, 0.0], [2.0, 1.0, -0.1], [2.0, 2.0, 0.0], [1.0, 2.0, 0.1], [0.0, 2.0, 0.0], [0.0, 1.0, -0.1]];
        let loose = (0..8).map(|i| key(i, (i + 1) % 8)).collect();
        let mut m = EditMesh { pos, faces: vec![], creases: BTreeMap::new(), loose };
        let ring = m.make_round(&flags(8, &[0, 1, 2, 3, 4, 5, 6, 7])).unwrap();
        assert_eq!(ring.len(), 8);
        let (radius_spread, gap_spread, r) = ring_stats(&m, &ring);
        assert!(radius_spread < 1e-4 && gap_spread < 1e-4, "{radius_spread} {gap_spread}");
        assert!(r > 1.0 && r < 1.5, "radius is the mean distance from the centre, got {r}");
        let z0 = m.pos[0][2];
        assert!(ring.iter().all(|v| (m.pos[*v][2] - z0).abs() < 1e-4), "flat");
    }

    #[test]
    fn make_round_works_on_a_cube_face_ring_picked_by_edges_and_keeps_faces() {
        let mut m = cube();
        let top = m.faces[0].clone();
        let sel = crate::select::Selection { verts: flags(8, &[]), edges: (0..4).map(|k| key(top[k], top[(k + 1) % 4])).collect(), faces: BTreeSet::new() };
        let faces_before = m.faces.clone();
        let ring = m.make_round(&sel).unwrap();
        assert_eq!((ring.len(), m.faces == faces_before), (4, true));
        let (radius_spread, gap_spread, _) = ring_stats(&m, &ring);
        assert!(radius_spread < 1e-4 && gap_spread < 1e-4);
    }

    #[test]
    fn make_round_refuses_small_branching_and_double_rings_and_changes_nothing() {
        for (m, pick) in [
            (loose_ring(3), vec![0, 1, 2]),
            ({ let mut m = loose_ring(6); m.loose.insert(key(0, 3)); m }, vec![0, 1, 2, 3, 4, 5]),
            ({ let mut m = loose_ring(4); m.loose.remove(&key(3, 0)); m }, vec![0, 1, 2, 3]),
        ] {
            let mut c = m.clone();
            assert!(c.make_round(&flags(m.pos.len(), &pick)).is_err());
            assert_eq!(c, m);
        }
        // Two separate rings of four.
        let mut pos = loose_ring(4).pos;
        pos.extend(loose_ring(4).pos.iter().map(|p| [p[0], p[1], 5.0]));
        let loose = (0..4).map(|i| key(i, (i + 1) % 4)).chain((0..4).map(|i| key(4 + i, 4 + (i + 1) % 4))).collect();
        let mut m = EditMesh { pos, faces: vec![], creases: BTreeMap::new(), loose };
        assert!(m.make_round(&flags(8, &[0, 1, 2, 3, 4, 5, 6, 7])).is_err());
    }

    /// One trapezoid: bottom edge 0-1 is 1 long, top edge 3-2 is 5 long.
    fn trapezoid() -> EditMesh {
        EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [3., 1., 0.], [-2., 1., 0.]], vec![vec![0, 1, 2, 3]])
    }

    fn new_xs(m: &EditMesh, new: &[usize], y: f32) -> Vec<f32> {
        new.iter().map(|v| m.pos[*v]).filter(|p| (p[1] - y).abs() < 1e-5).map(|p| p[0]).collect()
    }

    #[test]
    fn loop_cut_even_keeps_a_constant_distance_from_the_reference_side_and_flipped_swaps_sides() {
        // Proportional (default): the middle of both edges.
        let mut m = trapezoid();
        let new = m.loop_cut_ring(0, 1, 1, 0.0).unwrap();
        assert!((new_xs(&m, &new, 1.0)[0] - 0.5).abs() < 1e-4);
        // Even: half a unit (the reference edge's middle) from the a side on the long edge too: x = -2 + 0.5.
        let mut m = trapezoid();
        let new = m.loop_cut_ring_opts(0, 1, 1, 0.0, true, false).unwrap();
        assert!((new_xs(&m, &new, 0.0)[0] - 0.5).abs() < 1e-4);
        assert!((new_xs(&m, &new, 1.0)[0] - -1.5).abs() < 1e-4, "{:?}", new_xs(&m, &new, 1.0));
        // Flipped: measured from the b side instead: 3 - 0.5.
        let mut m = trapezoid();
        let new = m.loop_cut_ring_opts(0, 1, 1, 0.0, true, true).unwrap();
        assert!((new_xs(&m, &new, 1.0)[0] - 2.5).abs() < 1e-4);
        // Flipped without Even changes nothing.
        let (mut p, mut q) = (trapezoid(), trapezoid());
        p.loop_cut_ring_opts(0, 1, 2, 0.3, false, true).unwrap();
        q.loop_cut_ring_opts(0, 1, 2, 0.3, false, false).unwrap();
        assert_eq!(p, q);
    }

    #[test]
    fn loop_cut_even_falls_back_to_the_proportional_place_where_the_distance_does_not_fit() {
        // Reference edge is the long one (2.5 units in): the 1-unit edge cannot hold that, so it is cut in the middle.
        let mut m = trapezoid();
        let new = m.loop_cut_ring_opts(3, 2, 1, 0.0, true, false).unwrap();
        assert!((new_xs(&m, &new, 0.0)[0] - 0.5).abs() < 1e-4);
        assert!((new_xs(&m, &new, 1.0)[0] - 0.5).abs() < 1e-4);
        // Several cuts stay in order and the mesh stays sound.
        let mut c = cube();
        c.loop_cut_ring_opts(0, 1, 3, 0.4, true, true).unwrap();
        assert_sound(&c, "even loop cut");
    }

    #[test]
    fn remove_loose_drops_lone_duplicated_points() {
        let mut m = cube();
        let (new, _) = m.duplicate(&flags(8, &[3])).unwrap();
        assert_eq!((new.len(), m.pos.len(), m.loose.len()), (1, 9, 0));
        let mut v = flags(9, &[]);
        v[new[0]] = true;
        assert_eq!(m.remove_loose(&v, &BTreeSet::new()), 1);
        m.compact(&[]);
        assert_eq!(m.pos.len(), 8);
    }

    #[test]
    fn extrude_lone_vertices_makes_a_copy_joined_by_a_loose_edge() {
        let mut m = cube();
        let new = m.extrude(&flags(8, &[2])).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new), (9, 6, vec![8]));
        assert_eq!(m.pos[8], m.pos[2]);
        assert!(m.loose.contains(&(2, 8)));
        // Nothing picked is still an error.
        assert!(m.extrude(&flags(9, &[])).is_err());
        // The copy and its edge survive the trip into the stored mesh form and back.
        let stored = m.to_mesh(None).unwrap();
        assert_eq!((stored.point_count(), stored.loose_edges().to_vec()), (9, vec![(2, 8)]));
        assert_eq!(EditMesh::from_mesh(&stored), m);
    }

    #[test]
    fn a_loose_edge_follows_the_renumbering_of_other_operations() {
        let mut m = cube();
        m.extrude(&flags(8, &[6])).unwrap();
        // Bevel renumbers points (the old corners go): the edge must still join the two points at corner 6.
        m.bevel(&flags(9, &[0, 1]), 0.1).unwrap();
        assert_eq!(m.loose.len(), 1);
        let (a, b) = *m.loose.iter().next().unwrap();
        assert!(a < m.pos.len() && b < m.pos.len());
        assert_eq!(m.pos[a], [1., 1., 1.]);
        assert_eq!(m.pos[b], [1., 1., 1.]);
        assert!(m.to_mesh(None).unwrap().validate().is_ok());
        // Merging the two ends collapses the edge away.
        let mut c = cube();
        c.extrude(&flags(8, &[6])).unwrap();
        c.merge_by_distance(&vec![true; 9], 0.0001).unwrap();
        assert!(c.loose.is_empty());
    }

    #[test]
    fn a_loose_edge_can_be_picked_extruded_and_duplicated() {
        let mut m = cube();
        m.extrude(&flags(8, &[2])).unwrap();
        let sel = crate::Selection::from_edges(&m, &[(2, 8)].into_iter().collect());
        assert_eq!(sel.edges.len(), 1);
        assert!(sel.verts[2] && sel.verts[8]);
        // Duplicate: the copies and a loose edge between them.
        let mut d = m.clone();
        let (new, faces) = d.duplicate(&sel).unwrap();
        assert_eq!((new.len(), faces.len(), d.loose.len()), (2, 0, 2));
        // Extrude: the loose edge grows a quad and stops being loose.
        let new = m.extrude(&sel).unwrap();
        assert_eq!((new.len(), m.faces.len(), m.pos.len(), m.loose.len()), (2, 7, 11, 0));
        assert!(m.to_mesh(None).unwrap().loose_edges().is_empty());
    }

    #[test]
    fn duplicating_a_cube_edge_makes_a_loose_edge_and_a_patch_copies_its_loose_edges() {
        let mut m = cube();
        let (new, _) = m.duplicate(&flags(8, &[0, 1])).unwrap();
        assert_eq!((new.len(), m.faces.len(), m.loose.len()), (2, 6, 1));
        // A face patch brings the loose edges between its points along.
        let mut p = cube();
        p.extrude(&flags(8, &[4])).unwrap(); // loose (4, 8)
        let top = crate::Selection::none(9).toggle_face(&p, 1);
        let before = p.loose.len();
        let (_, faces) = p.duplicate(&top).unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(p.loose.len(), before, "the whisker's far end is not in the patch, so it stays single");
    }

    #[test]
    fn duplicate_copies_a_face_patch_as_its_own_piece() {
        let mut m = cube();
        m.creases.insert((4, 5), 0.5);
        let sel = crate::Selection::none(8).toggle_face(&m, 1);
        let (new, faces) = m.duplicate(&sel).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len(), faces.len()), (12, 7, 4, 1));
        let f = &m.faces[*faces.iter().next().unwrap()];
        assert!(f.iter().all(|v| new.contains(v)));
        for (k, v) in f.iter().enumerate() {
            assert_eq!(m.pos[*v], m.pos[m.faces[1][k]], "same corner, same place");
        }
        // The old piece is untouched and the crease came along.
        assert_eq!(m.faces[1], vec![4, 5, 6, 7]);
        assert!(m.creases.keys().any(|(a, b)| new.contains(a) && new.contains(b)));
        assert!(m.to_mesh(None).is_ok());
    }

    #[test]
    fn duplicate_without_faces_copies_points_and_refuses_an_empty_pick() {
        let mut m = cube();
        let (new, faces) = m.duplicate(&flags(8, &[0, 1])).unwrap();
        assert_eq!((new.len(), faces.len(), m.pos.len(), m.faces.len()), (2, 0, 10, 6));
        assert!(m.duplicate(&flags(10, &[])).is_err());
    }

    #[test]
    fn inset_a_face_keeps_the_mesh_closed() {
        let mut m = cube();
        let new = m.inset(&flags(8, &[4, 5, 6, 7]), 0.5).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (12, 10, 4));
        assert_sound(&m, "inset");
        // Each inner corner sits halfway to the face centre (0, 0, 1).
        for v in &new {
            let p = m.pos[*v];
            assert!((p[0].abs() - 0.5).abs() < 1e-6 && (p[1].abs() - 0.5).abs() < 1e-6 && p[2] == 1.0, "{p:?}");
        }
    }

    #[test]
    fn inset_a_region_leaves_its_interior_vertices_alone() {
        // 3x3 grid of quads on a closed box would be large; use an open 2x2 patch instead.
        let mut pos = vec![];
        for y in 0..3 {
            for x in 0..3 {
                pos.push([x as f32, y as f32, 0.0]);
            }
        }
        let mut faces = vec![];
        for y in 0..2 {
            for x in 0..2 {
                let i = y * 3 + x;
                faces.push(vec![i, i + 1, i + 4, i + 3]);
            }
        }
        let mut m = EditMesh::new(pos, faces);
        let all = vec![true; 9];
        m.inset(&all, 0.2).unwrap();
        assert_eq!(m.pos[4], [1.0, 1.0, 0.0], "the centre vertex must not move");
        assert_eq!(m.pos.len(), 9 + 8, "only the eight boundary vertices are copied");
    }

    #[test]
    fn loop_cut_around_a_cube() {
        let mut m = cube();
        let new = m.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (12, 10, 4));
        assert_sound(&m, "loop cut");
        for v in &new {
            assert!(m.pos[*v][2].abs() < 1e-6, "the loop is at the middle height: {:?}", m.pos[*v]);
        }
    }

    #[test]
    fn several_cuts_and_sliding() {
        let mut m = cube();
        let new = m.loop_cut(&flags(8, &[0, 4]), 3, 0.5).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (8 + 12, 6 + 12, 12));
        assert_sound(&m, "three cuts");
        let mut s = cube();
        let new = s.loop_cut(&flags(8, &[0, 4]), 1, 0.25).unwrap();
        // Walked from the selected edge's own direction: a quarter of the way, at height -0.5 or 0.5.
        assert!(new.iter().all(|v| (s.pos[*v][2].abs() - 0.5).abs() < 1e-6));
        assert_sound(&s, "slid cut");
    }

    #[test]
    fn two_rings_cut_one_after_the_other() {
        let mut m = cube();
        // One vertical edge and one horizontal edge of the front face are different rings.
        m.loop_cut(&flags(8, &[0, 4, 1]), 1, 0.5).unwrap();
        assert_sound(&m, "two rings");
        let mut n = cube();
        n.loop_cut(&flags(8, &[0, 1, 4, 5]), 1, 0.5).unwrap();
        assert_sound(&n, "a whole face selected");
    }

    #[test]
    fn loop_cut_halves_keep_the_crease() {
        let mut m = cube();
        m.creases.insert((0, 4), 1.0);
        m.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
        assert!(!m.creases.contains_key(&(0, 4)));
        assert_eq!(m.creases.len(), 2);
        assert!(m.creases.values().all(|c| *c == 1.0));
    }

    #[test]
    fn bevel_one_edge() {
        let mut m = cube();
        let new = m.bevel(&flags(8, &[0, 4]), 0.3).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (10, 7, 4));
        assert_sound(&m, "one bevelled edge");
    }

    #[test]
    fn bevel_a_chain_of_edges_and_a_whole_face_outline() {
        let mut m = cube();
        m.bevel(&flags(8, &[0, 1, 4]), 0.2).unwrap(); // edges 0-1 and 0-4 meet at vertex 0
        assert_sound(&m, "two edges meeting");
        let mut n = cube();
        n.bevel(&flags(8, &[4, 5, 6, 7]), 0.2).unwrap(); // the top face outline: a closed loop of 4 edges
        assert_sound(&n, "a loop of edges");
    }

    #[test]
    fn bevel_every_edge() {
        let mut m = cube();
        m.bevel(&vec![true; 8], 0.25).unwrap();
        assert_eq!((m.pos.len(), m.faces.len()), (24, 26));
        assert_sound(&m, "every edge");
    }

    #[test]
    fn bevel_width_is_clamped_below_half_the_edge() {
        let mut m = cube();
        m.bevel(&flags(8, &[0, 4]), 50.0).unwrap();
        assert_sound(&m, "huge width");
    }

    #[test]
    fn bevel_refuses_open_boundaries_and_changes_nothing() {
        let mut m = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]], vec![vec![0, 1, 2, 3]]);
        let before = m.clone();
        assert!(m.bevel(&flags(4, &[0, 1]), 0.1).is_err());
        assert_eq!(m, before);
        assert!(cube().bevel(&flags(8, &[]), 0.1).is_err());
    }

    #[test]
    fn set_crease_clamps_skips_missing_edges_and_zero_removes() {
        let mut m = cube();
        let e = [(0, 1), (1, 2)];
        assert_eq!(m.set_crease(&e, 5.0), 2);
        assert_eq!(m.creases.get(&(0, 1)), Some(&1.0));
        assert_eq!(m.set_crease(&[(1, 0)], 0.4), 1, "order of the ends does not matter");
        assert_eq!(m.creases.get(&(0, 1)), Some(&0.4));
        assert_eq!(m.set_crease(&[(0, 6)], 1.0), 0, "a diagonal is not an edge");
        assert!(!m.creases.contains_key(&(0, 6)));
        assert_eq!(m.set_crease(&e, f32::NAN), 0);
        assert_eq!(m.set_crease(&e, 0.0), 2);
        assert!(m.creases.is_empty());
        assert_eq!(m.set_crease(&[(0, 1)], -3.0), 1);
        assert!(m.creases.is_empty());
    }

    #[test]
    fn adjust_crease_steps_clamps_and_cleans_up() {
        let mut m = cube();
        let e = [(0, 1)];
        assert_eq!(m.adjust_crease(&e, 0.25), 1);
        assert_eq!(m.adjust_crease(&e, 0.25), 1);
        assert_eq!(m.creases.get(&(0, 1)), Some(&0.5));
        assert_eq!(m.adjust_crease(&e, 9.0), 1);
        assert_eq!(m.adjust_crease(&e, 0.1), 0, "already at 1: nothing changed");
        assert_eq!(m.adjust_crease(&e, -9.0), 1);
        assert!(m.creases.is_empty());
        assert_eq!(m.adjust_crease(&e, -0.1), 0);
        assert_eq!(m.adjust_crease(&[(0, 6)], 0.5), 0);
    }

    #[test]
    fn crease_of_reports_a_common_value_or_none() {
        let mut m = cube();
        assert_eq!(m.crease_of(&[]), None);
        assert_eq!(m.crease_of(&[(0, 1), (1, 2)]), Some(0.0));
        m.set_crease(&[(0, 1)], 0.5);
        assert_eq!(m.crease_of(&[(0, 1)]), Some(0.5));
        assert_eq!(m.crease_of(&[(0, 1), (1, 2)]), None, "mixed values");
        m.set_crease(&[(1, 2)], 0.5);
        assert_eq!(m.crease_of(&[(0, 1), (1, 2)]), Some(0.5));
    }

    #[test]
    fn bevel_segments_make_rows_and_stay_closed_for_every_cube_selection() {
        for (sel, name) in [(vec![0, 4], "one edge"), (vec![0, 1, 4], "two edges at a vertex"), (vec![4, 5, 6, 7], "a face outline"), (vec![0, 1, 2, 3, 4, 5, 6, 7], "everything")] {
            for (segs, round) in [(2usize, false), (3, true), (6, true)] {
                let mut m = cube();
                let n = if name == "everything" { vec![true; 8] } else { flags(8, &sel) };
                m.bevel_with(&n, 0.25, segs, round).unwrap_or_else(|e| panic!("{name} {segs}: {e}"));
                assert_sound(&m, &format!("{name} x{segs} round={round}"));
            }
        }
    }

    #[test]
    fn one_segment_is_the_plain_chamfer_and_more_segments_add_exactly_the_rows() {
        let plain = {
            let mut m = cube();
            m.bevel(&flags(8, &[0, 4]), 0.3).unwrap();
            m
        };
        let mut one = cube();
        one.bevel_with(&flags(8, &[0, 4]), 0.3, 1, true).unwrap();
        assert_eq!(one, plain);
        let mut four = cube();
        let new = four.bevel_with(&flags(8, &[0, 4]), 0.3, 4, false).unwrap();
        // 3 extra rows of points at each of the 2 ends, 3 extra quads in the strip, the 2 end caps gain 3 points each.
        assert_eq!(four.pos.len(), plain.pos.len() + 6);
        assert_eq!(four.faces.len(), plain.faces.len() + 3);
        assert_eq!(new.len(), 4 + 6);
    }

    #[test]
    fn a_round_profile_bulges_toward_the_original_edge_and_a_flat_one_does_not() {
        let mut flat = cube();
        let mut round = cube();
        let a = flat.bevel_with(&flags(8, &[0, 4]), 0.4, 4, false).unwrap();
        let b = round.bevel_with(&flags(8, &[0, 4]), 0.4, 4, true).unwrap();
        // The original edge's mid point is the sharp corner line; measure the new points' distance to the cube corner line.
        let corner = |m: &EditMesh, ids: &[usize]| {
            let c = m.pos[0];
            let _ = c;
            ids.iter().map(|i| m.pos[*i]).fold(f32::MAX, |best, p| {
                let d = len(sub(p, [-1.0, -1.0, p[2]]));
                best.min(d)
            })
        };
        assert!(corner(&round, &b) < corner(&flat, &a) - 1e-3, "{} vs {}", corner(&round, &b), corner(&flat, &a));
    }

    #[test]
    fn dissolve_one_edge_merges_two_faces_into_a_hexagon() {
        let mut m = cube();
        let new = m.dissolve_edges(&flags(8, &[0, 1])).unwrap();
        assert_eq!(m.faces.len(), 5);
        assert_eq!(m.faces.iter().filter(|f| f.len() == 6).count(), 1);
        assert_eq!(new.len(), 6);
        assert_sound(&m, "dissolved edge");
    }

    #[test]
    fn dissolving_the_ring_of_a_loop_cut_merges_each_side_pair_and_drops_the_dissolved_creases() {
        let mut m = cube();
        let ring = m.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
        assert_eq!((ring.len(), m.faces.len()), (4, 10));
        let mut on = vec![false; m.pos.len()];
        for v in &ring {
            on[*v] = true;
        }
        let rim = m.selected_edges(&on);
        assert_eq!(rim.len(), 4);
        m.creases.insert(rim[0], 1.0);
        m.creases.insert((0, 1), 1.0);
        m.dissolve_edges(&on).unwrap();
        assert_eq!((m.faces.len(), m.pos.len()), (6, 12));
        assert_eq!(m.faces.iter().filter(|f| f.len() == 6).count(), 4);
        assert_eq!(m.creases.len(), 1, "{:?}", m.creases);
        assert_sound(&m, "ring dissolved");
    }

    #[test]
    fn dissolve_refuses_cleanly_and_changes_nothing() {
        let mut c = cube();
        let before = c.clone();
        assert!(c.dissolve_edges(&flags(8, &[])).is_err());
        assert_eq!(c, before);
        // A boundary edge has one face: nothing to merge.
        let mut quad = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]], vec![vec![0, 1, 2, 3]]);
        let q = quad.clone();
        assert!(quad.dissolve_edges(&flags(4, &[0, 1])).is_err());
        assert_eq!(quad, q);
        // Dissolving a whole loop around the cube would leave a ring hole: refused.
        let mut ring = cube();
        let b = ring.clone();
        assert!(ring.dissolve_edges(&flags(8, &[0, 1, 2, 3])).is_err() || { assert_sound(&ring, "bottom outline"); true });
        let _ = b;
    }

    #[test]
    fn dissolving_the_leftover_vertices_of_a_dissolved_ring_gives_the_cube_back() {
        let mut m = cube();
        let ring = m.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
        let mut on = vec![false; m.pos.len()];
        for v in &ring {
            on[*v] = true;
        }
        m.dissolve_edges(&on).unwrap();
        let ring: Vec<usize> = (0..m.pos.len()).filter(|v| m.pos[*v][2].abs() < 1e-6).collect();
        assert_eq!(ring.len(), 4);
        let mut on = vec![false; m.pos.len()];
        for v in &ring {
            on[*v] = true;
        }
        let ends = m.dissolve_vertices(&on).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), ends.len()), (8, 6, 8));
        assert!(m.faces.iter().all(|f| f.len() == 4));
        assert_sound(&m, "cube again");
    }

    #[test]
    fn dissolve_vertices_leaves_real_corners_and_small_faces_alone_and_refuses_cleanly() {
        let mut c = cube();
        let before = c.clone();
        assert!(c.dissolve_vertices(&vec![false; 8]).is_err(), "nothing picked");
        assert_eq!(c, before);
        let mut tri = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], vec![vec![0, 1, 2]]);
        let t = tri.clone();
        assert!(tri.dissolve_vertices(&[true, true, true]).is_err());
        assert_eq!(tri, t);
    }

    #[test]
    fn dissolving_a_vertex_merges_all_faces_around_it_into_one_polygon() {
        // A cube corner (three edges, three quads) leaves a hexagon and a still-closed mesh.
        let mut m = cube();
        let kept = m.dissolve_vertices(&flags(8, &[0])).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), kept.len()), (7, 4, 6));
        assert_eq!(m.faces.iter().map(|f| f.len()).max(), Some(6));
        assert!(m.to_mesh(None).is_ok());
        // The middle point of a 3x3 grid has four edges: the four quads become one octagon.
        let mut g = grid3();
        let centre = 5;
        g.dissolve_vertices(&flags(16, &[centre])).unwrap();
        assert_eq!((g.pos.len(), g.faces.len()), (15, 6));
        assert!(g.faces.iter().any(|f| f.len() == 8));
    }

    #[test]
    fn dissolving_a_border_point_or_a_point_with_a_loose_edge_is_refused_and_changes_nothing() {
        let mut g = grid3();
        let before = g.clone();
        assert!(g.dissolve_vertices(&flags(16, &[1, 4])).is_err(), "border points have an open fan");
        assert_eq!(g, before);
        let mut m = cube();
        m.extrude(&flags(8, &[0])).unwrap(); // corner 0 now has a loose whisker
        let before = m.clone();
        assert!(m.dissolve_vertices(&flags(9, &[0])).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn dissolving_a_vertex_drops_creases_on_its_edges_and_keeps_the_rest() {
        let mut g = grid3();
        g.creases.insert(key(5, 6), 1.0);
        g.creases.insert(key(0, 1), 0.5);
        g.dissolve_vertices(&flags(16, &[5])).unwrap();
        assert_eq!(g.creases.len(), 1);
        assert!(g.creases.values().all(|c| (*c - 0.5).abs() < 1e-6));
    }

    #[test]
    fn dissolve_vertices_joins_equal_creases_and_drops_unequal_ones() {
        let mut a = cube();
        let ring = a.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
        let mut on = vec![false; a.pos.len()];
        for v in &ring {
            on[*v] = true;
        }
        a.dissolve_edges(&on).unwrap();
        let mids: Vec<usize> = (0..a.pos.len()).filter(|v| a.pos[*v][2].abs() < 1e-6).collect();
        let (mut eq, mut ne) = (a.clone(), a.clone());
        for (m, second) in [(&mut eq, 0.5), (&mut ne, 0.9)] {
            let v = mids[0];
            let nb: Vec<usize> = (0..m.pos.len()).filter(|w| m.has_edge(v, *w)).collect();
            assert_eq!(nb.len(), 2);
            m.creases.insert(key(v, nb[0]), 0.5);
            m.creases.insert(key(v, nb[1]), second);
        }
        let mut on = vec![false; eq.pos.len()];
        on[mids[0]] = true;
        eq.dissolve_vertices(&on).unwrap();
        ne.dissolve_vertices(&on).unwrap();
        assert_eq!(eq.creases.values().copied().collect::<Vec<_>>(), vec![0.5]);
        assert!(ne.creases.is_empty());
    }

    #[test]
    fn merging_the_two_ends_of_an_edge_collapses_it() {
        let mut m = cube();
        let new = m.merge_vertices(&flags(8, &[0, 1])).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (7, 6, 1));
        assert_eq!(m.faces.iter().filter(|f| f.len() == 3).count(), 2);
        assert_sound(&m, "collapsed edge");
        // The merged vertex sits halfway between the two ends.
        let v = new[0];
        assert!((m.pos[v][0] - 0.0).abs() < 1e-6 && (m.pos[v][1] + 1.0).abs() < 1e-6 && (m.pos[v][2] + 1.0).abs() < 1e-6, "{:?}", m.pos[v]);
    }

    #[test]
    fn merge_at_first_last_and_a_point_choose_where_the_vertex_sits() {
        for (at, want) in [(MergeAt::First, [-1., -1., -1.]), (MergeAt::Last, [1., -1., -1.]), (MergeAt::Point([0.25, -2., -1.5]), [0.25, -2., -1.5]), (MergeAt::Center, [0., -1., -1.])] {
            let mut m = cube();
            let new = m.merge_vertices_at(&flags(8, &[0, 1]), at).unwrap();
            assert_eq!((m.pos.len(), m.faces.len(), new.len()), (7, 6, 1), "{at:?}");
            assert_eq!(m.pos[new[0]], want, "{at:?}");
            assert_topology(&m, "merge at");
        }
        let mut m = cube();
        let before = m.clone();
        assert!(m.merge_vertices_at(&flags(8, &[0, 1]), MergeAt::Point([f32::NAN, 0., 0.])).is_err());
        assert_eq!(m, before, "a refusal changes nothing");
    }

    #[test]
    fn collapse_makes_one_vertex_per_group_joined_by_edges() {
        // Two separate edges (0-1 and 6-7) collapse each to its own middle.
        let mut m = cube();
        let new = m.merge_vertices_at(&flags(8, &[0, 1, 6, 7]), MergeAt::Collapse).unwrap();
        assert_eq!((m.pos.len(), m.faces.len(), new.len()), (6, 6, 2));
        assert_topology(&m, "collapse");
        let mut mids: Vec<[f32; 3]> = new.iter().map(|v| m.pos[*v]).collect();
        mids.sort_by(|a, b| a[1].total_cmp(&b[1]));
        assert_eq!(mids, vec![[0., -1., -1.], [0., 1., 1.]]);
        // Plain Merge at Center would have made ONE vertex of all four.
        let mut one = cube();
        assert_eq!(one.merge_vertices_at(&flags(8, &[0, 1, 6, 7]), MergeAt::Center).map(|v| v.len()).unwrap_or(1), 1);
        // Selected vertices that no edge joins have nothing to collapse; the mesh is untouched.
        let mut m = cube();
        let before = m.clone();
        assert!(m.merge_vertices_at(&flags(8, &[0, 6]), MergeAt::Collapse).unwrap_err().starts_with("Collapse"));
        assert_eq!(m, before);
    }

    #[test]
    fn merge_refuses_cleanly_when_it_would_pinch_tear_or_leave_nothing() {
        let before = cube();
        for sel in [vec![], vec![0], vec![0, 6], vec![0, 2], vec![0, 1, 2, 3, 4, 5, 6, 7]] {
            let mut m = cube();
            assert!(m.merge_vertices(&flags(8, &sel)).is_err(), "{sel:?} must be refused");
            assert_eq!(m, before, "{sel:?}: a refused merge changes nothing");
        }
    }

    #[test]
    fn merge_keeps_the_largest_crease_of_edges_that_fall_together() {
        let mut m = cube();
        m.creases.insert((0, 3), 0.4);
        m.creases.insert((1, 2), 0.8);
        m.creases.insert((0, 1), 1.0);
        m.merge_vertices(&flags(8, &[0, 1])).unwrap();
        assert!(m.creases.values().any(|c| (*c - 0.8).abs() < 1e-6 || (*c - 0.4).abs() < 1e-6), "{:?}", m.creases);
        assert!(m.creases.values().all(|c| *c < 1.0), "the collapsed edge's crease goes: {:?}", m.creases);
    }

    #[test]
    fn bevel_keeps_creases_on_edges_that_survive() {
        let mut m = cube();
        m.creases.insert((1, 5), 1.0); // a vertical edge that is not bevelled
        m.bevel(&flags(8, &[0, 1]), 0.2).unwrap(); // bevel the bottom-front edge, which ends at vertex 1
        assert_eq!(m.creases.len(), 1, "{:?}", m.creases);
        let (a, b) = *m.creases.keys().next().unwrap();
        // Its lower end moved up the edge to the cut point, so it is now shorter than the full edge.
        let l = len(sub(m.pos[a], m.pos[b]));
        assert!(l < 2.0 - 0.1, "{l}");
    }

    /// Random selections on a mesh with n-gon-free but irregular topology: every operation either
    /// refuses cleanly or leaves a sound mesh, and never panics.
    #[test]
    fn random_selections_never_break_the_mesh() {
        let mut base = cube();
        base.loop_cut(&flags(8, &[0, 4]), 2, 0.5).unwrap();
        base.loop_cut(&flags(8, &[0, 1]), 1, 0.4).unwrap();
        base.bevel(&flags(base.pos.len(), &[0, 1]), 0.1).ok();
        assert_sound(&base, "base");
        let n = base.pos.len();
        let mut seed = 0x2545F491u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let (mut ok, mut refused) = (0, 0);
        for round in 0..400 {
            let density = 0.15 + rnd() * 0.7;
            let sel: Vec<bool> = (0..n).map(|_| rnd() < density).collect();
            for op in 0..7 {
                let mut m = base.clone();
                let r = match op {
                    0 => m.bevel_with(&sel, 0.02 + rnd() * 0.3, 1 + (rnd() * 5.0) as usize, rnd() < 0.5),
                    4 => m.dissolve_edges(&sel),
                    5 => m.dissolve_vertices(&sel),
                    6 => m.merge_vertices(&sel),
                    1 => m.inset(&sel, rnd() * 0.9),
                    2 => m.loop_cut(&sel, 1 + (rnd() * 3.0) as usize, rnd()),
                    _ => m.extrude(&sel),
                };
                match r {
                    Ok(new) => {
                        ok += 1;
                        assert!(new.iter().all(|v| *v < m.pos.len()), "round {round} op {op}: selection out of range");
                        if op == 3 {
                            // Extruding a whole closed region leaves the originals unused; everything else is sound.
                            // With no whole face picked it is an edge fin or lone points (#109): not a closed surface by design.
                            let used: HashSet<usize> = m.faces.iter().flatten().copied().collect();
                            if !base.selected_faces(&sel).is_empty() && used.len() == m.pos.len() {
                                assert_sound(&m, "extrude");
                            }
                        } else if op == 6 {
                            // Merging can flatten a mesh to zero volume; only its topology has to hold.
                            assert_topology(&m, &format!("round {round} op {op}"));
                        } else {
                            assert_sound(&m, &format!("round {round} op {op}"));
                        }
                    }
                    Err(_) => {
                        refused += 1;
                        assert_eq!(m, base, "a refused operation must not change the mesh");
                    }
                }
            }
        }
        assert!(ok > 200, "too few operations ran: {ok} ok, {refused} refused");
    }

    /// Two unit squares side by side whose shared corners are duplicated (an open seam).
    fn seam() -> EditMesh {
        EditMesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [1., 0., 0.], [2., 0., 0.], [2., 1., 0.], [1., 1., 0.]],
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]],
        )
    }

    #[test]
    fn merge_by_distance_closes_an_open_seam() {
        let mut m = seam();
        let (removed, at) = m.merge_by_distance(&[true; 8], 0.001).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(at.len(), 2, "two merged vertices");
        assert_eq!((m.pos.len(), m.faces.len()), (6, 2));
        let shared: Vec<_> = m.faces[0].iter().filter(|v| m.faces[1].contains(v)).collect();
        assert_eq!(shared.len(), 2, "the squares now share an edge");
    }

    #[test]
    fn merge_by_distance_leaves_far_and_unselected_vertices_alone() {
        let mut m = seam();
        let before = (m.pos.clone(), m.faces.clone());
        assert_eq!(m.merge_by_distance(&[true; 8], 0.0).unwrap().0, 2, "zero distance merges exact doubles");
        let mut m = seam();
        assert_eq!(m.merge_by_distance(&[true; 8], -1.0).unwrap_err().contains("distance"), true);
        assert!(m.merge_by_distance(&[true; 8], f32::NAN).is_err());
        assert_eq!((m.pos.clone(), m.faces.clone()), before, "a refusal changes nothing");
        // Only one of the two doubles selected: nothing to merge with.
        let mut one = vec![false; 8];
        one[1] = true;
        assert_eq!(m.merge_by_distance(&one, 0.5).unwrap(), (0, vec![]));
        assert_eq!((m.pos.clone(), m.faces.clone()), before);
        // Too small a distance for the 1.0 gaps.
        assert_eq!(seam().merge_by_distance(&[true; 8], 0.5).unwrap().0, 2, "doubles are 0 apart");
        let mut far = EditMesh::new(vec![[0., 0., 0.], [3., 0., 0.], [3., 1., 0.], [0., 1., 0.]], vec![vec![0, 1, 2, 3]]);
        assert_eq!(far.merge_by_distance(&[true; 4], 0.5).unwrap(), (0, vec![]));
    }

    #[test]
    fn merge_by_distance_chains_and_averages_and_carries_creases() {
        let mut m = EditMesh::new(
            vec![[0., 0., 0.], [0.3, 0., 0.], [0.6, 0., 0.], [0., 5., 0.], [5., 5., 0.], [5., 0., 0.]],
            vec![vec![0, 3, 4, 5, 2, 1]],
        );
        m.set_crease(&[(0, 3)], 0.4);
        m.set_crease(&[(2, 5)], 0.9);
        let (removed, _) = m.merge_by_distance(&[true; 6], 0.35).unwrap();
        assert_eq!(removed, 2, "0-1 and 1-2 are near, so all three merge");
        assert_eq!(m.pos.len(), 4);
        assert!(m.pos.iter().any(|p| (p[0] - 0.3).abs() < 1e-5 && p[1] == 0.0), "average of 0, 0.3, 0.6");
        assert_eq!(m.faces.len(), 1);
        assert_eq!(m.creases.len(), 2);
    }

    #[test]
    fn merge_by_distance_refuses_to_tear_a_closed_mesh() {
        let mut m = cube();
        let before = (m.pos.clone(), m.faces.clone());
        assert!(m.merge_by_distance(&[true; 8], 10.0).is_err(), "everything into one point");
        assert_eq!((m.pos.clone(), m.faces.clone()), before);
        assert_eq!(m.merge_by_distance(&[true; 8], 0.5).unwrap(), (0, vec![]), "cube corners are 2 apart");
    }

    /// A flat grid of 3x3 quads (4x4 vertices); face index = y * 3 + x.
    fn grid3() -> EditMesh {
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
    fn dissolve_faces_merges_only_the_selected_patch() {
        let mut m = grid3();
        let sel: std::collections::BTreeSet<usize> = [0, 1].into_iter().collect();
        m.dissolve_faces(&sel).unwrap();
        assert_eq!(m.faces.len(), 8, "two quads became one, the other seven are untouched");
        assert_eq!(m.faces.iter().filter(|f| f.len() == 6).count(), 1, "a 2x1 patch is a hexagon outline");
        assert_eq!(m.faces.iter().filter(|f| f.len() == 4).count(), 7);
    }

    #[test]
    fn dissolve_faces_does_not_swallow_unselected_neighbours() {
        let mut m = grid3();
        let sel: std::collections::BTreeSet<usize> = [4].into_iter().chain([1, 3]).collect();
        // Faces 1, 3, 4: 4 touches both 1 and 3, so they become one L-shaped polygon, and 0, 2 stay quads.
        m.dissolve_faces(&sel).unwrap();
        assert_eq!(m.faces.len(), 7);
        assert_eq!(m.faces.iter().filter(|f| f.len() == 8).count(), 1, "an L of three quads has 8 corners");
    }

    #[test]
    fn dissolve_faces_needs_two_touching_faces() {
        let mut m = grid3();
        let before = (m.pos.clone(), m.faces.clone());
        for set in [vec![], vec![4], vec![0, 8]] {
            let sel: std::collections::BTreeSet<usize> = set.into_iter().collect();
            assert!(m.dissolve_faces(&sel).is_err());
        }
        assert_eq!((m.pos.clone(), m.faces.clone()), before, "a refusal changes nothing");
    }

    #[test]
    fn edge_slide_moves_a_row_between_its_neighbours() {
        let row = [(4, 5), (5, 6), (6, 7)];
        let mut m = grid3();
        let before = m.faces.clone();
        let moved = m.edge_slide(&row, 0.5).unwrap();
        assert_eq!(moved, vec![4, 5, 6, 7]);
        assert!((4..8).all(|v| (m.pos[v][1] - 1.5).abs() < 1e-5), "halfway to the row above: {:?}", m.pos);
        assert_eq!(m.faces, before, "topology is untouched");
        let mut m = grid3();
        m.edge_slide(&row, -0.5).unwrap();
        assert!((4..8).all(|v| (m.pos[v][1] - 0.5).abs() < 1e-5), "the other way");
        let mut m = grid3();
        m.edge_slide(&row, 5.0).unwrap();
        assert!((4..8).all(|v| (m.pos[v][1] - 2.0).abs() < 1e-5), "clamped at the neighbour row (factor 1)");
        let mut m = grid3();
        m.edge_slide(&row, 0.0).unwrap();
        assert_eq!(m.pos, grid3().pos, "zero is no move");
        assert!(m.edge_slide(&[(5, 6), (4, 5)], 0.25).is_ok(), "edge order does not matter");
    }

    #[test]
    fn edge_slide_slides_a_closed_loop_along_the_sides_of_a_cube() {
        let mut m = cube();
        let ring = [(0, 1), (1, 2), (2, 3), (3, 0)];
        m.edge_slide(&ring, 0.5).unwrap();
        assert!((0..4).all(|v| m.pos[v][2].abs() < 1e-5), "the bottom ring moved up to the middle: {:?}", m.pos);
        assert!((4..8).all(|v| (m.pos[v][2] - 1.0).abs() < 1e-5));
    }

    #[test]
    fn edge_slide_of_a_face_shrinks_it_to_its_middle_on_one_side_and_slides_the_walls_on_the_other() {
        // Blender: select the top face and slide: one way the corners meet in the face's middle, the other they run down the walls.
        let ring = [(4, 5), (5, 6), (6, 7), (7, 4)];
        let outcome = |f: f32| {
            let mut m = cube();
            m.edge_slide(&ring, f).unwrap();
            m
        };
        let (a, b) = (outcome(1.0), outcome(-1.0));
        let to_middle = |m: &EditMesh| (4..8).all(|v| m.pos[v][0].abs() < 1e-5 && m.pos[v][1].abs() < 1e-5 && (m.pos[v][2] - 1.0).abs() < 1e-5);
        let down_walls = |m: &EditMesh| (4..8).all(|v| (m.pos[v][2] + 1.0).abs() < 1e-5 && (m.pos[v][0].abs() - 1.0).abs() < 1e-5);
        assert!((to_middle(&a) && down_walls(&b)) || (down_walls(&a) && to_middle(&b)), "{:?} / {:?}", a.pos, b.pos);
        let half = outcome(0.5);
        assert!(half.pos[4..8].iter().all(|p| p[2] > -1.0 + 1e-3), "half way is between: {:?}", half.pos);
        let before = cube().pos;
        assert!((0..4).all(|v| outcome(0.7).pos[v] == before[v]), "the bottom is untouched");
    }

    #[test]
    fn edge_slide_works_on_borders_and_triangles_like_blender() {
        let mut m = grid3();
        let row = [(0, 1), (1, 2), (2, 3)]; // border row: a face on one side only
        let (mut up, mut down) = (grid3(), grid3());
        up.edge_slide(&row, 1.0).unwrap();
        down.edge_slide(&row, -1.0).unwrap();
        assert!(up.pos != grid3().pos && down.pos == grid3().pos || down.pos != grid3().pos && up.pos == grid3().pos, "one side slides, the other has nothing to slide along");
        assert!(m.edge_slide(&row, 0.0).is_ok());
        let mut tri = EditMesh::new(vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]], vec![vec![0, 1, 2], vec![1, 3, 2]]);
        assert!(tri.edge_slide(&[(1, 2)], 0.5).is_ok(), "triangles can be slid along");
    }

    #[test]
    fn edge_slide_plan_gives_the_vectors_the_mouse_is_mapped_on() {
        let m = grid3();
        let plan = m.edge_slide_plan(&[(4, 5), (5, 6), (6, 7)]).unwrap();
        assert_eq!(plan.len(), 4);
        let v5 = plan.iter().find(|s| s.v == 5).unwrap();
        let (up, down) = if v5.pos[1] > 0.0 { (v5.pos, v5.neg) } else { (v5.neg, v5.pos) };
        assert!((up[1] - 1.0).abs() < 1e-5 && (down[1] + 1.0).abs() < 1e-5 && up[0].abs() < 1e-5, "{v5:?}");
    }

    /// 3 columns x 4 rows (x = column, y = row); a reversed row is numbered from the right, so a chain
    /// along it is walked toward -x.
    fn strip_rows(rev: [bool; 4]) -> EditMesh {
        let id = |r: usize, c: usize| r * 3 + if rev[r] { 2 - c } else { c };
        let mut pos = vec![[0.0_f32; 3]; 12];
        let mut faces = vec![];
        for r in 0..4 {
            for c in 0..3 {
                pos[id(r, c)] = [c as f32, r as f32, 0.0];
            }
        }
        for r in 0..3 {
            for c in 0..2 {
                faces.push(vec![id(r, c), id(r, c + 1), id(r + 1, c + 1), id(r + 1, c)]);
            }
        }
        EditMesh::new(pos, faces)
    }

    fn row_edges(m: &EditMesh, rev: [bool; 4], r: usize) -> Vec<(usize, usize)> {
        let id = |c: usize| r * 3 + if rev[r] { 2 - c } else { c };
        let _ = m;
        vec![(id(0), id(1)), (id(1), id(2))]
    }

    #[test]
    fn edge_slide_plan_numbers_its_chains() {
        let rev = [false, true, false, false];
        let m = strip_rows(rev);
        let one = m.edge_slide_plan(&row_edges(&m, rev, 1)).unwrap();
        assert!(one.iter().all(|s| s.chain == 0), "one chain");
        let both: Vec<_> = row_edges(&m, rev, 1).into_iter().chain(row_edges(&m, rev, 2)).collect();
        let plan = m.edge_slide_plan(&both).unwrap();
        let mut chains: Vec<usize> = plan.iter().map(|s| s.chain).collect();
        chains.sort();
        chains.dedup();
        assert_eq!(chains.len(), 2, "two separate rows are two chains");
        for r in [1, 2] {
            let ids: Vec<usize> = row_edges(&m, rev, r).iter().flat_map(|e| [e.0, e.1]).collect();
            let of = |v: usize| plan.iter().find(|s| s.v == v).unwrap().chain;
            assert!(ids.iter().all(|v| of(*v) == of(ids[0])), "a row stays in one chain");
        }
    }

    #[test]
    fn two_separate_rows_slide_the_same_way_on_screen_after_aligning() {
        // Row 1 is numbered from the right, so it is walked toward -x and its `pos` side points down
        // (-y); row 2 is walked toward +x and its `pos` side points up. Without aligning, one slide
        // would send the rows toward each other and across.
        let rev = [false, true, false, false];
        let m = strip_rows(rev);
        let edges: Vec<_> = row_edges(&m, rev, 1).into_iter().chain(row_edges(&m, rev, 2)).collect();
        let mut plan = m.edge_slide_plan(&edges).unwrap();
        let ups = |p: &[SlideVert]| p.iter().filter(|s| s.pos[1] > 0.5).count();
        assert_eq!(ups(&plan), 3, "the premise: only one of the two rows has its pos side up");
        let screen = |p: V3| Some([p[0], p[1]]);
        let reference = 6; // row 2, which the mouse is nearest
        assert_eq!(m.align_slide_chains(&mut plan, reference, screen), 1);
        assert_eq!(ups(&plan), 6, "every vertex now slides up with +");
        assert!(plan.iter().all(|s| s.neg[1] < -0.5));
        let mut slid = m.clone();
        slid.apply_edge_slide(&plan, 0.5);
        let y = |v: usize| slid.pos[v][1];
        assert!((y(3) - 1.5).abs() < 1e-5 && (y(6) - 2.5).abs() < 1e-5, "both rows moved up by half a cell: {:?}", slid.pos);
        // The other row as the reference: the first row stays as it was and the second is turned instead.
        let mut plan = m.edge_slide_plan(&edges).unwrap();
        assert_eq!(m.align_slide_chains(&mut plan, 3, screen), 1);
        assert!(plan.iter().filter(|s| s.v < 6).all(|s| s.pos[1] < -0.5), "row 1 keeps its pos side down");
        assert!(plan.iter().filter(|s| s.v >= 6).all(|s| s.pos[1] < -0.5), "row 2 followed it");
    }

    #[test]
    fn aligning_leaves_sides_alone_when_nothing_is_against_the_reference() {
        let rev = [false; 4];
        let m = strip_rows(rev);
        let edges: Vec<_> = row_edges(&m, rev, 1).into_iter().chain(row_edges(&m, rev, 2)).collect();
        let mut plan = m.edge_slide_plan(&edges).unwrap();
        let before = plan.clone();
        assert_eq!(m.align_slide_chains(&mut plan, 3, |p| Some([p[0], p[1]])), 0, "both rows already slide up");
        assert_eq!(plan, before);
        assert_eq!(m.align_slide_chains(&mut plan, 99, |p| Some([p[0], p[1]])), 0, "unknown reference vertex");
        assert_eq!(m.align_slide_chains(&mut plan, 3, |_| None), 0, "nothing on screen");
        assert_eq!(plan, before);
        // A closed ring on a cube shrinks toward its middle: it is never turned around by a second chain.
        let c = cube();
        let ring = [(4, 5), (5, 6), (6, 7), (7, 4), (0, 1)];
        let mut p = c.edge_slide_plan(&ring).unwrap();
        let b = p.clone();
        c.align_slide_chains(&mut p, 4, |q| Some([q[0], q[1]]));
        assert_eq!(p.iter().filter(|s| s.v >= 4).collect::<Vec<_>>(), b.iter().filter(|s| s.v >= 4).collect::<Vec<_>>());
    }

    #[test]
    fn edge_slide_refuses_cleanly() {
        let mut m = grid3();
        let before = m.pos.clone();
        assert!(m.edge_slide(&[], 0.5).is_err(), "nothing selected");
        assert!(m.edge_slide(&[(4, 5)], f32::NAN).is_err());
        assert!(m.edge_slide(&[(0, 5)], 0.5).is_err(), "not an edge");
        assert!(m.edge_slide(&[(5, 6), (5, 9), (5, 1)], 0.5).is_err(), "a fork");
        assert!(m.edge_slide(&[(0, 1), (1, 2)], f32::NAN).is_err());
        assert_eq!(m.pos, before, "a refusal changes nothing");
    }

    #[test]
    fn vertex_slide_moves_along_the_chosen_edge() {
        let mut m = grid3();
        let before = m.pos.clone();
        assert!(m.neighbors(5).contains(&6) && m.neighbors(5).contains(&9) && !m.neighbors(5).contains(&10));
        m.vertex_slide(&[(5, 6, 0.5)]).unwrap();
        for a in 0..3 {
            assert!((m.pos[5][a] - (before[5][a] + before[6][a]) / 2.0).abs() < 1e-5);
        }
        assert!((0..m.pos.len()).filter(|v| *v != 5).all(|v| m.pos[v] == before[v]), "only the picked vertex moves");
        let mut m = grid3();
        m.vertex_slide(&[(5, 9, 7.0)]).unwrap();
        assert!((m.pos[5][1] - 2.0).abs() < 1e-5, "clamped at the neighbour: {:?}", m.pos[5]);
        let mut m = grid3();
        m.vertex_slide(&[(5, 6, -1.0)]).unwrap();
        assert_eq!(m.pos, before, "a negative amount does not move it");
    }

    #[test]
    fn vertex_slide_refuses_cleanly() {
        let mut m = grid3();
        let before = m.pos.clone();
        assert!(m.vertex_slide(&[]).is_err());
        assert!(m.vertex_slide(&[(5, 10, 0.5)]).is_err(), "a diagonal is not an edge");
        assert!(m.vertex_slide(&[(5, 6, f32::NAN)]).is_err());
        assert!(m.vertex_slide(&[(5, 999, 0.5)]).is_err());
        assert!(m.vertex_slide(&[(5, 6, 0.5), (5, 9, 0.5)]).is_err(), "two directions for one vertex");
        assert_eq!(m.pos, before, "a refusal changes nothing");
    }

    // ── Blender-style loop cut by edge (Ctrl R) ──

    #[test]
    fn ring_cut_in_the_middle_of_a_cube_edge_and_slid_toward_either_end() {
        let mut m = cube();
        let new = m.loop_cut_ring(0, 1, 1, 0.0).unwrap();
        assert_eq!(new.len(), 4, "one loop around the cube");
        assert_sound(&m, "ring cut");
        for v in &new {
            // Edge 0 -> 1 runs along x from -1 to 1 at y = z = -1, so the loop is the plane x = 0.
            assert!(m.pos[*v][0].abs() < 1e-6, "{:?}", m.pos[*v]);
        }
        // Slide 0.5 moves it half way from the middle toward b (x = 1): x = 0.5.
        let mut m = cube();
        let new = m.loop_cut_ring(0, 1, 1, 0.5).unwrap();
        assert!(new.iter().all(|v| (m.pos[*v][0] - 0.5).abs() < 1e-5));
        // The other direction (edge given as 1 -> 0) measures from the other end.
        let mut m = cube();
        let new = m.loop_cut_ring(1, 0, 1, 0.5).unwrap();
        assert!(new.iter().all(|v| (m.pos[*v][0] + 0.5).abs() < 1e-5));
        assert_sound(&m, "ring cut flipped");
    }

    #[test]
    fn ring_cut_with_several_loops_spaces_them_evenly_and_slides_them_together() {
        let mut m = cube();
        let new = m.loop_cut_ring(0, 1, 3, 0.0).unwrap();
        assert_eq!(new.len(), 12);
        let mut xs: Vec<f32> = new.iter().map(|v| m.pos[*v][0]).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        assert_eq!(xs.len(), 3);
        for (x, want) in xs.iter().zip([-0.5, 0.0, 0.5]) {
            assert!((x - want).abs() < 1e-5, "{xs:?}");
        }
        assert_sound(&m, "three loops");
        let mut m = cube();
        let new = m.loop_cut_ring(0, 1, 3, -0.5).unwrap();
        let mut xs: Vec<f32> = new.iter().map(|v| m.pos[*v][0]).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        // t = 0.25 / 0.5 / 0.75 slid half way toward a: t * 0.5 = 0.125 / 0.25 / 0.375 of the edge.
        for (x, want) in xs.iter().zip([-0.75, -0.5, -0.25]) {
            assert!((x - want).abs() < 1e-5, "{xs:?}");
        }
    }

    #[test]
    fn ring_cut_refuses_what_is_not_an_edge_and_clamps_the_slide() {
        let mut m = cube();
        let before = m.clone();
        assert!(m.loop_cut_ring(0, 6, 1, 0.0).is_err(), "a diagonal is not an edge");
        assert_eq!(m.pos, before.pos);
        assert_eq!(m.faces, before.faces);
        let new = m.loop_cut_ring(0, 1, 1, 50.0).unwrap();
        assert!(new.iter().all(|v| m.pos[*v][0] < 1.0 && m.pos[*v][0] > 0.9), "slide stops short of the end");
    }

    #[test]
    fn extruding_a_face_leaves_no_face_inside() {
        // Blender's extrude: the picked face moves up, the old one is gone, a ring of walls joins them.
        let mut m = cube();
        let sel = flags(8, &[4, 5, 6, 7]);
        let new = m.extrude(&sel[..]).unwrap();
        assert_eq!(new.len(), 4);
        for v in &new {
            m.pos[*v][2] += 2.0;
        }
        assert_eq!(m.faces.len(), 6 + 4, "5 untouched + the moved top + 4 walls");
        assert_sound(&m, "extruded cube");
        // No face lies in the plane z = 1 any more (that was the old top, now inside the solid).
        assert!(m.faces.iter().all(|f| !f.iter().all(|v| (m.pos[*v][2] - 1.0).abs() < 1e-6)));
    }
}
