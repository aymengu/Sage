//! Brush dabs that continue into neighbouring patches (multires sculpting).
//!
//! `DispStore::stamp` works in one patch's own uv, so a dab near a patch edge stops there and the
//! neighbour's tile does not know about it. Here the cage's adjacency gives, for every shared
//! edge, the exact map from one patch's uv frame to the neighbour's (a rotation / reflection plus a
//! shift, all whole numbers, since every patch is a unit square with corners 0 (0,0), 1 (1,0),
//! 2 (1,1), 3 (0,1)). A dab then spreads breadth-first: the centre is carried across each edge the
//! disc reaches, so both sides stamp the same profile and their tiles agree along the seam.
//!
//! Limits: the map is an isometry in uv, so the neighbour's brush radius is whatever the caller
//! says for it (`radius_of`); tiles agree along a seam only while neighbouring patches are about
//! the same size and shape (true for the near-uniform pre-refined cage, not for a thin sliver next
//! to a big quad). Around a vertex that does not have four quads the two ways round disagree; the
//! first one reached wins, so a dab there is approximate away from the shared edges.

use std::collections::{HashMap, VecDeque};

use crate::displacement::DispStore;

/// uv of each quad corner, in the order the shaders and `limit` use.
const CORNER: [[i32; 2]; 4] = [[0, 0], [1, 0], [1, 1], [0, 1]];
/// How many patches away from the start a dab may travel (a safety bound for huge radii).
const MAX_HOPS: u32 = 8;

/// The map from one patch's uv to a neighbour's across their shared edge:
/// `q = m * p + o`, `m` made of -1, 0 and 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// The neighbouring patch.
    pub patch: u32,
    m: [[i32; 2]; 2],
    o: [i32; 2],
}

impl Link {
    /// A point of the first patch's uv plane (it may lie outside the unit square) in the neighbour's.
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        [
            self.m[0][0] as f32 * p[0] + self.m[0][1] as f32 * p[1] + self.o[0] as f32,
            self.m[1][0] as f32 * p[0] + self.m[1][1] as f32 * p[1] + self.o[1] as f32,
        ]
    }
}

/// Which patches touch which across an edge, with the uv maps between them.
#[derive(Clone, Debug, Default)]
pub struct PatchGraph {
    /// `links[patch][edge]`: edge `e` runs from corner `e` to corner `e + 1`. `None` on a boundary
    /// or where more than two quads share the edge.
    links: Vec<[Option<Link>; 4]>,
}

fn sub(a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

/// `a * b^T`.
fn outer(a: [i32; 2], b: [i32; 2]) -> [[i32; 2]; 2] {
    [[a[0] * b[0], a[0] * b[1]], [a[1] * b[0], a[1] * b[1]]]
}

impl PatchGraph {
    /// Builds the graph for a cage's quads (patch `i` is quad `i`).
    pub fn new(quads: &[[u32; 4]]) -> Self {
        // Every undirected edge -> the (quad, edge) pairs that use it.
        let mut by_edge: HashMap<(u32, u32), Vec<(usize, usize)>> = HashMap::new();
        for (qi, q) in quads.iter().enumerate() {
            for e in 0..4 {
                let (a, b) = (q[e], q[(e + 1) % 4]);
                if a != b {
                    by_edge.entry((a.min(b), a.max(b))).or_default().push((qi, e));
                }
            }
        }
        let mut links = vec![[None; 4]; quads.len()];
        for uses in by_edge.values() {
            if let [(qa, ea), (qb, eb)] = uses[..] {
                if qa == qb {
                    continue;
                }
                links[qa][ea] = Some(Self::link(quads, qa, ea, qb, eb));
                links[qb][eb] = Some(Self::link(quads, qb, eb, qa, ea));
            }
        }
        Self { links }
    }

    /// The map from quad `a`'s uv to quad `b`'s across `a`'s edge `ea` = `b`'s edge `eb`.
    fn link(quads: &[[u32; 4]], a: usize, ea: usize, b: usize, eb: usize) -> Link {
        let (pa, qa) = (CORNER[ea], CORNER[(ea + 1) % 4]);
        // The shared edge's start vertex, as a's corner `ea`, sits at which end of b's edge?
        let x = quads[a][ea];
        let (pb, qb) = if quads[b][eb] == x { (CORNER[eb], CORNER[(eb + 1) % 4]) } else { (CORNER[(eb + 1) % 4], CORNER[eb]) };
        // Along the edge: a's edge direction goes to b's. Across it: out of a goes into b.
        let (ea_dir, eb_dir) = (sub(qa, pa), sub(qb, pb));
        let a_in = sub([1, 1], add(pa, qa));
        let a_out = [-a_in[0], -a_in[1]];
        let b_in = sub([1, 1], add(pb, qb));
        let (m1, m2) = (outer(eb_dir, ea_dir), outer(b_in, a_out));
        let m = [[m1[0][0] + m2[0][0], m1[0][1] + m2[0][1]], [m1[1][0] + m2[1][0], m1[1][1] + m2[1][1]]];
        let o = sub(pb, [m[0][0] * pa[0] + m[0][1] * pa[1], m[1][0] * pa[0] + m[1][1] * pa[1]]);
        Link { patch: b as u32, m, o }
    }

    /// How many patches the graph covers.
    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    /// The links out of `patch`, one per edge that has a neighbour, with the edge number.
    pub fn links(&self, patch: u32) -> impl Iterator<Item = (usize, Link)> + '_ {
        self.links.get(patch as usize).into_iter().flat_map(|l| l.iter().enumerate().filter_map(|(e, l)| l.map(|l| (e, l))))
    }
}

/// Distance from `p` to the unit square (0 inside it).
fn dist_to_square(p: [f32; 2]) -> f32 {
    let dx = (0.0 - p[0]).max(p[0] - 1.0).max(0.0);
    let dy = (0.0 - p[1]).max(p[1] - 1.0).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

/// Adds a dab of `amount` centred at `centre` (uv of `patch`, which may lie a little outside it) to
/// `patch` and to every patch its disc reaches through the graph. `radius_of(p)` is the dab's radius
/// in patch `p`'s own uv. Returns the number of samples changed over all patches.
pub fn stamp_across(store: &mut DispStore, graph: &PatchGraph, patch: u32, centre: [f32; 2], radius_of: &dyn Fn(u32) -> f32, amount: f32) -> usize {
    if patch as usize >= graph.len() {
        return 0;
    }
    let mut seen = vec![patch];
    let mut queue = VecDeque::from([(patch, centre, 0u32)]);
    let mut changed = 0;
    while let Some((p, c, hops)) = queue.pop_front() {
        let r = radius_of(p);
        changed += store.stamp(p, c, r, amount);
        if hops >= MAX_HOPS {
            continue;
        }
        for (_, link) in graph.links(p) {
            if seen.contains(&link.patch) {
                continue;
            }
            let nc = link.apply(c);
            // Only go on where the disc really reaches the neighbour's square.
            if dist_to_square(nc) < radius_of(link.patch) {
                seen.push(link.patch);
                queue.push_back((link.patch, nc, hops + 1));
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::displacement::TILE_EDGE;
    use crate::{cage::Cage, limit};
    use glam::Vec3;

    fn sphere() -> (Cage, Vec<[Vec3; 16]>) {
        let m = forge_geometry::quad_sphere(1.0, 2).to_mesh(None).unwrap();
        let cage = Cage::from_mesh(&m).unwrap();
        let patches = limit::build(&cage).unwrap();
        (cage, patches)
    }

    fn valence(quads: &[[u32; 4]], v: u32) -> usize {
        quads.iter().filter(|q| q.contains(&v)).count()
    }

    #[test]
    fn every_patch_of_a_closed_cage_has_four_linked_neighbours() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        assert_eq!(g.len(), 96);
        for p in 0..96 {
            assert_eq!(g.links(p).count(), 4, "patch {p}");
        }
        // Linked back: the neighbour's link to us exists, and the two maps undo each other.
        for p in 0..96u32 {
            for (_, l) in g.links(p) {
                let back = g.links(l.patch).find(|(_, b)| b.patch == p).expect("symmetric").1;
                for pt in [[0.25, 0.75], [-0.3, 0.4], [1.2, 0.9]] {
                    let r = back.apply(l.apply(pt));
                    assert!((r[0] - pt[0]).abs() < 1e-6 && (r[1] - pt[1]).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn the_map_sends_a_shared_edge_to_the_same_surface_points() {
        let (cage, patches) = sphere();
        let g = PatchGraph::new(&cage.quads);
        for p in 0..96u32 {
            for (e, l) in g.links(p) {
                for k in 0..=8 {
                    let t = k as f32 / 8.0;
                    // The point t along a's edge e (corner e to corner e + 1).
                    let (c0, c1) = (CORNER[e], CORNER[(e + 1) % 4]);
                    let a_uv = [c0[0] as f32 + (c1[0] - c0[0]) as f32 * t, c0[1] as f32 + (c1[1] - c0[1]) as f32 * t];
                    let b_uv = l.apply(a_uv);
                    assert!(b_uv.iter().all(|c| (-1e-6..=1.0 + 1e-6).contains(c)), "{b_uv:?}");
                    let (pa, pb) = (limit::eval(&patches[p as usize], a_uv[0], a_uv[1]), limit::eval(&patches[l.patch as usize], b_uv[0].clamp(0.0, 1.0), b_uv[1].clamp(0.0, 1.0)));
                    assert!(pa.distance(pb) < 1e-5, "patch {p} edge {e} t {t}: {pa:?} vs {pb:?}");
                }
            }
        }
    }

    #[test]
    fn a_point_just_across_an_edge_lands_inside_the_neighbour() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        for p in 0..96u32 {
            for (e, l) in g.links(p) {
                let (c0, c1) = (CORNER[e], CORNER[(e + 1) % 4]);
                let mid = [(c0[0] + c1[0]) as f32 / 2.0, (c0[1] + c1[1]) as f32 / 2.0];
                let out = [(1 - (c0[0] + c1[0])) as f32 * -0.2, (1 - (c0[1] + c1[1])) as f32 * -0.2];
                let q = l.apply([mid[0] + out[0], mid[1] + out[1]]);
                assert!(q.iter().all(|c| (0.0..=1.0).contains(c)) && dist_to_square(q) == 0.0, "{q:?}");
            }
        }
    }

    /// The tile values along a's edge `e` and the matching samples of b's tile.
    fn seam(store: &DispStore, g: &PatchGraph, a: u32, e: usize, l: Link) -> Vec<(f32, f32)> {
        let last = (TILE_EDGE - 1) as f32;
        let (c0, c1) = (CORNER[e], CORNER[(e + 1) % 4]);
        (0..TILE_EDGE)
            .map(|k| {
                let t = k as f32 / last;
                let a_uv = [c0[0] as f32 + (c1[0] - c0[0]) as f32 * t, c0[1] as f32 + (c1[1] - c0[1]) as f32 * t];
                let b_uv = l.apply(a_uv);
                let _ = g;
                (store.sample(a, a_uv), store.sample(l.patch, b_uv))
            })
            .collect()
    }

    #[test]
    fn a_dab_near_an_edge_leaves_both_tiles_equal_along_the_seam() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        let mut store = DispStore::new();
        // Close to patch 5's edge 1 (u = 1), a third of the way along it.
        let n = stamp_across(&mut store, &g, 5, [0.93, 0.35], &|_| 0.2, 0.01);
        assert!(n > 0);
        assert!(store.len() >= 2, "the neighbour got a tile too");
        let mut checked = 0;
        for p in 0..96u32 {
            for (e, l) in g.links(p) {
                for (a, b) in seam(&store, &g, p, e, l) {
                    assert!((a - b).abs() < 1e-6, "patch {p} edge {e}: {a} vs {b}");
                    if a != 0.0 {
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 50, "the dab must really cross a seam ({checked})");
    }

    #[test]
    fn a_dab_on_the_edge_itself_splits_evenly() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        let mut store = DispStore::new();
        stamp_across(&mut store, &g, 10, [1.0, 0.5], &|_| 0.15, 0.02);
        let (e, l) = g.links(10).find(|(e, _)| *e == 1).unwrap();
        let s = seam(&store, &g, 10, e, l);
        assert!(s.iter().all(|(a, b)| (a - b).abs() < 1e-6));
        // The peak sits mid-seam at the full amount, from both sides.
        let mid = s[TILE_EDGE / 2];
        assert!((mid.0 - 0.02).abs() < 1e-5 && (mid.1 - 0.02).abs() < 1e-5, "{mid:?}");
    }

    #[test]
    fn a_dab_on_a_vertex_gives_every_patch_around_it_the_full_amount() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        for want in [3, 4] {
            let v = (0..cage.pos.len() as u32).find(|&v| valence(&cage.quads, v) == want).expect("a vertex of that valence");
            let around: Vec<(u32, usize)> = cage.quads.iter().enumerate().filter_map(|(i, q)| q.iter().position(|&x| x == v).map(|c| (i as u32, c))).collect();
            let (p0, c0) = around[0];
            let mut store = DispStore::new();
            stamp_across(&mut store, &g, p0, [CORNER[c0][0] as f32, CORNER[c0][1] as f32], &|_| 0.2, 0.05);
            for (p, c) in around {
                let h = store.sample(p, [CORNER[c][0] as f32, CORNER[c][1] as f32]);
                assert!((h - 0.05).abs() < 1e-5, "valence {want}: patch {p} corner {c} has {h}");
            }
        }
    }

    #[test]
    fn a_dab_stays_local_and_does_nothing_for_empty_input() {
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        let mut store = DispStore::new();
        // In the middle of a patch with a small radius: one tile only.
        stamp_across(&mut store, &g, 0, [0.5, 0.5], &|_| 0.1, 0.01);
        assert_eq!(store.len(), 1);
        // Nothing: no radius, no amount, a patch that does not exist.
        let mut empty = DispStore::new();
        assert_eq!(stamp_across(&mut empty, &g, 0, [0.5, 0.5], &|_| 0.0, 0.01), 0);
        assert_eq!(stamp_across(&mut empty, &g, 0, [0.5, 0.5], &|_| 0.1, 0.0), 0);
        assert_eq!(stamp_across(&mut empty, &g, 500, [0.5, 0.5], &|_| 0.1, 0.01), 0);
        assert!(empty.is_empty());
    }

    #[test]
    fn a_huge_dab_is_bounded_and_boundary_edges_have_no_link() {
        // A single quad: all four edges are boundary.
        let g = PatchGraph::new(&[[0, 1, 2, 3]]);
        assert_eq!(g.links(0).count(), 0);
        let mut s = DispStore::new();
        assert!(stamp_across(&mut s, &g, 0, [0.5, 0.5], &|_| 5.0, 0.01) > 0);
        assert_eq!(s.len(), 1);
        // A whole sphere with a radius bigger than the patches: finishes, touches many patches.
        let (cage, _) = sphere();
        let g = PatchGraph::new(&cage.quads);
        let mut s = DispStore::new();
        stamp_across(&mut s, &g, 0, [0.5, 0.5], &|_| 2.5, 0.001);
        assert!(s.len() > 4 && s.len() <= 96);
    }
}
