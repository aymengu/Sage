//! Shortest path between two picked elements (Ctrl+click in Edit Mode).
//!
//! Vertices and edges are joined along the mesh's edges, faces along the edges they share. Blender's path is the
//! shortest by length only, so among paths of nearly the same length it zig-zags. Here every turn costs a little
//! extra (`TURN`), which makes the path run straight along a loop where one exists, take the fewest bends on a grid,
//! and come out the same every time (ties are broken by index).

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeSet, BinaryHeap, HashMap};

use crate::edit_ops::EditMesh;
use crate::select::Selection;

type V3 = [f32; 3];

/// Extra cost of a turn, as a share of the next edge's length: 0 when the path goes straight on, this much
/// at a right angle... twice that for a U-turn.
const TURN: f32 = 0.25;

/// An element picked with the mouse, in the select mode it was picked in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Vert(usize),
    /// (low, high) vertex indices.
    Edge(usize, usize),
    Face(usize),
}

#[derive(Clone, Copy, PartialEq)]
struct Cost(f32);
impl Eq for Cost {}
impl PartialOrd for Cost {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cost {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0)
    }
}

struct Graph {
    adj: Vec<Vec<usize>>,
    pts: Vec<V3>,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn len(a: V3) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Vertices joined by the mesh's edges (face edges and loose edges).
fn vertex_graph(m: &EditMesh) -> Graph {
    let n = m.pos.len();
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for f in m.faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) {
        for k in 0..f.len() {
            let (a, b) = (f[k], f[(k + 1) % f.len()]);
            if a != b {
                adj[a].insert(b);
                adj[b].insert(a);
            }
        }
    }
    for (a, b) in m.loose.iter().filter(|(a, b)| *a < n && *b < n && a != b) {
        adj[*a].insert(*b);
        adj[*b].insert(*a);
    }
    Graph { adj: adj.into_iter().map(|s| s.into_iter().collect()).collect(), pts: m.pos.clone() }
}

/// Faces joined across the edges they share; a face sits at its middle.
fn face_graph(m: &EditMesh) -> Graph {
    let n = m.pos.len();
    let ok = |f: &Vec<usize>| f.len() >= 3 && f.iter().all(|v| *v < n);
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let mut pts = Vec::with_capacity(m.faces.len());
    for (i, f) in m.faces.iter().enumerate() {
        if ok(f) {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
            }
            let mut c = [0.0_f32; 3];
            for v in f {
                for a in 0..3 {
                    c[a] += m.pos[*v][a] / f.len() as f32;
                }
            }
            pts.push(c);
        } else {
            pts.push([0.0; 3]);
        }
    }
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); m.faces.len()];
    for fs in by_edge.values().filter(|fs| fs.len() == 2) {
        adj[fs[0]].insert(fs[1]);
        adj[fs[1]].insert(fs[0]);
    }
    Graph { adj: adj.into_iter().map(|s| s.into_iter().collect()).collect(), pts }
}

/// The cheapest route from any of `sources` to any of `targets` (node indices), turns included. `None` when
/// they are not connected.
fn route(g: &Graph, sources: &[usize], targets: &[usize]) -> Option<Vec<usize>> {
    let mut is_target = vec![false; g.adj.len()];
    for t in targets {
        if *t < is_target.len() {
            is_target[*t] = true;
        }
    }
    if let Some(s) = sources.iter().find(|s| **s < is_target.len() && is_target[**s]) {
        return Some(vec![*s]);
    }
    // A state is "came from `.0`, now at `.1`", so a turn can be priced.
    let mut best: HashMap<(usize, usize), f32> = HashMap::new();
    let mut from: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    let mut heap: BinaryHeap<(Reverse<Cost>, usize, usize)> = BinaryHeap::new();
    for &s in sources.iter().filter(|s| **s < g.adj.len()) {
        for &n in &g.adj[s] {
            let c = len(sub(g.pts[n], g.pts[s])) + 1e-6;
            if best.get(&(s, n)).is_none_or(|b| c < *b) {
                best.insert((s, n), c);
                heap.push((Reverse(Cost(c)), s, n));
            }
        }
    }
    while let Some((Reverse(Cost(c)), p, v)) = heap.pop() {
        if best.get(&(p, v)).is_some_and(|b| c > *b) {
            continue;
        }
        if is_target[v] {
            let mut st = (p, v);
            let mut path = vec![];
            loop {
                path.push(st.1);
                match from.get(&st) {
                    Some(prev) => st = *prev,
                    None => {
                        path.push(st.0);
                        break;
                    }
                }
            }
            path.reverse();
            return Some(path);
        }
        let d_in = sub(g.pts[v], g.pts[p]);
        for &n in &g.adj[v] {
            if n == p {
                continue;
            }
            let d_out = sub(g.pts[n], g.pts[v]);
            let (li, lo) = (len(d_in).max(1e-12), len(d_out).max(1e-12));
            let cos = (d_in[0] * d_out[0] + d_in[1] * d_out[1] + d_in[2] * d_out[2]) / (li * lo);
            let turn = (1.0 - cos) * 0.5;
            let nc = c + lo * (1.0 + TURN * turn * 2.0) + 1e-6;
            if best.get(&(v, n)).is_none_or(|b| nc < *b) {
                best.insert((v, n), nc);
                from.insert((v, n), (p, v));
                heap.push((Reverse(Cost(nc)), v, n));
            }
        }
    }
    None
}

impl Selection {
    /// Ctrl+click: the shortest path from the element `from` to the element `to` (both vertices, both edges
    /// or both faces; anything else gives `None`, as does no way between them), added to this selection, or
    /// taken out of it with `remove`. Vertices and edges run along edges (an edge pick counts as its two ends,
    /// and the path includes both edges); faces run across shared edges. Turns cost a little, see the module.
    pub fn path_to(&self, m: &EditMesh, from: Pick, to: Pick, remove: bool) -> Option<Selection> {
        let n = m.pos.len();
        match (from, to) {
            (Pick::Vert(a), Pick::Vert(b)) if a < n && b < n => {
                let path = route(&vertex_graph(m), &[a], &[b])?;
                let mut verts = self.verts.clone();
                verts.resize(n, false);
                for v in path {
                    verts[v] = !remove;
                }
                Some(Selection::from_verts(m, verts))
            }
            (Pick::Edge(a0, a1), Pick::Edge(b0, b1)) if a0.max(a1) < n && b0.max(b1) < n => {
                let path = route(&vertex_graph(m), &[a0, a1], &[b0, b1])?;
                let mut set = self.edges.clone();
                let mut edges: Vec<(usize, usize)> = path.windows(2).map(|w| (w[0].min(w[1]), w[0].max(w[1]))).collect();
                edges.push((a0.min(a1), a0.max(a1)));
                edges.push((b0.min(b1), b0.max(b1)));
                for e in edges {
                    if remove {
                        set.remove(&e);
                    } else {
                        set.insert(e);
                    }
                }
                Some(Selection::from_edges(m, &set))
            }
            (Pick::Face(a), Pick::Face(b)) if a < m.faces.len() && b < m.faces.len() => {
                let path = route(&face_graph(m), &[a], &[b])?;
                let mut set = self.faces.clone();
                for f in path {
                    if remove {
                        set.remove(&f);
                    } else {
                        set.insert(f);
                    }
                }
                Some(Selection::from_faces(m, &set))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad_sphere::quad_sphere;

    /// An `n` x `n` grid of quads in the XY plane; vertex (x, y) is `y * (n + 1) + x`.
    fn grid(n: usize) -> EditMesh {
        let w = n + 1;
        let pos = (0..w * w).map(|i| [(i % w) as f32, (i / w) as f32, 0.0]).collect();
        let mut faces = vec![];
        for y in 0..n {
            for x in 0..n {
                let a = y * w + x;
                faces.push(vec![a, a + 1, a + w + 1, a + w]);
            }
        }
        EditMesh::new(pos, faces)
    }

    #[test]
    fn a_vertex_path_goes_from_one_to_the_other_along_edges() {
        let m = quad_sphere(1.0, 2);
        let adj = vertex_graph(&m).adj;
        let (a, b) = (0, 50);
        let s = Selection::none(m.pos.len()).path_to(&m, Pick::Vert(a), Pick::Vert(b), false).unwrap();
        assert!(s.verts[a] && s.verts[b]);
        // The picked vertices are one chain: walking from `a` over picked vertices reaches `b`.
        let mut seen = vec![false; m.pos.len()];
        let mut todo = vec![a];
        while let Some(v) = todo.pop() {
            if std::mem::replace(&mut seen[v], true) {
                continue;
            }
            todo.extend(adj[v].iter().copied().filter(|w| s.verts[*w]));
        }
        assert!(seen[b]);
    }

    #[test]
    fn the_path_with_fewest_turns_wins_on_a_grid() {
        let m = grid(4);
        // Corner to opposite corner: every monotone staircase is as long as the L, the L has one turn.
        let s = Selection::none(m.pos.len()).path_to(&m, Pick::Vert(0), Pick::Vert(24), false).unwrap();
        let on: Vec<usize> = (0..m.pos.len()).filter(|v| s.verts[*v]).collect();
        // Selected vertices of an L along two sides: 9 (and no vertex inside the grid).
        assert_eq!(on.len(), 9, "{on:?}");
        assert!(on.iter().all(|v| v % 5 == 0 || v % 5 == 4 || v / 5 == 0 || v / 5 == 4));
        let again = Selection::none(m.pos.len()).path_to(&m, Pick::Vert(0), Pick::Vert(24), false).unwrap();
        assert_eq!(again, s, "the same click gives the same path");
    }

    #[test]
    fn edge_and_face_paths_include_both_ends_and_can_be_taken_out() {
        let m = grid(4);
        let n = m.pos.len();
        let e = Selection::none(n).path_to(&m, Pick::Edge(0, 1), Pick::Edge(3, 4), false).unwrap();
        assert!(e.edges.contains(&(0, 1)) && e.edges.contains(&(3, 4)) && e.edges.contains(&(1, 2)) && e.edges.contains(&(2, 3)));
        let f = Selection::none(n).path_to(&m, Pick::Face(0), Pick::Face(15), false).unwrap();
        assert!(f.faces.contains(&0) && f.faces.contains(&15));
        assert_eq!(f.faces.len(), 7, "faces along two sides of the grid");
        let gone = f.path_to(&m, Pick::Face(0), Pick::Face(15), true).unwrap();
        assert!(gone.faces.is_empty());
    }

    #[test]
    fn unconnected_or_mismatched_picks_give_nothing() {
        let mut m = grid(1);
        m.pos.push([9.0, 9.0, 0.0]);
        let s = Selection::none(m.pos.len());
        assert!(s.path_to(&m, Pick::Vert(0), Pick::Vert(4), false).is_none());
        assert!(s.path_to(&m, Pick::Vert(0), Pick::Face(0), false).is_none());
    }

    #[test]
    fn the_smart_loop_goes_on_through_a_three_faced_corner_and_plain_loops_stop() {
        let m = quad_sphere(1.0, 2);
        let topo_adj = vertex_graph(&m).adj;
        // A cube corner: the 8 original vertices have three neighbours.
        let corner = (0..m.pos.len()).find(|v| topo_adj[*v].len() == 3).unwrap();
        let w = topo_adj[corner][0];
        let e = (corner.min(w), corner.max(w));
        let start = Selection::none(m.pos.len()).toggle_edge(&m, e.0, e.1);
        let plain = start.edge_loops(&m);
        let smart = start.edge_loops_smart(&m);
        assert!(smart.edges.contains(&e));
        assert!(smart.edges.len() > plain.edges.len(), "plain {} smart {}", plain.edges.len(), smart.edges.len());
        assert!(smart.edges.iter().all(|e| topo_adj[e.0].contains(&e.1)));
        // A regular loop is the same for both.
        let mid = (0..m.pos.len()).find(|v| topo_adj[*v].len() == 4).unwrap();
        let w = topo_adj[mid][0];
        let reg = Selection::none(m.pos.len()).toggle_edge(&m, mid.min(w), mid.max(w));
        assert!(reg.edge_loops_smart(&m).edges.is_superset(&reg.edge_loops(&m).edges));
    }
}
