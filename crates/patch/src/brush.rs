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

use glam::Vec3;

use crate::cage::Cage;
use crate::displacement::DispStore;
use crate::limit::PatchCtrl;
use crate::pick::{eval_derivs, pick_ray, PatchHit};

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
    stamp_across_with(store, graph, patch, centre, radius_of, &|_| amount)
}

/// [`stamp_across`] with the height per patch too: `amount_of(p)` is the dab's height in patch `p`'s
/// tile units (a fraction of that patch's size), so one world height can be put on patches of
/// different sizes.
pub fn stamp_across_with(store: &mut DispStore, graph: &PatchGraph, patch: u32, centre: [f32; 2], radius_of: &dyn Fn(u32) -> f32, amount_of: &dyn Fn(u32) -> f32) -> usize {
    if patch as usize >= graph.len() {
        return 0;
    }
    let mut seen = vec![patch];
    let mut queue = VecDeque::from([(patch, centre, 0u32)]);
    let mut changed = 0;
    while let Some((p, c, hops)) = queue.pop_front() {
        let r = radius_of(p);
        changed += store.stamp(p, c, r, amount_of(p));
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

/// The size the shaders call `patch_s`: the longest axis-aligned extent of a quad's two diagonals.
/// Tile heights are a fraction of it, and the brush radius in uv is a world radius divided by it.
pub fn patch_scale(pos: &[Vec3], quad: [u32; 4]) -> f32 {
    let p = |k: usize| pos[quad[k] as usize];
    let (d0, d1) = ((p(2) - p(0)).abs(), (p(3) - p(1)).abs());
    d0.max_element().max(d1.max_element()) + 1e-30
}

/// What a sculpt stroke needs from a cage: the exact patches to pick on, how they touch, and how big each is.
#[derive(Clone, Debug)]
pub struct PatchPick {
    ctrl: Vec<PatchCtrl>,
    graph: PatchGraph,
    size: Vec<f32>,
}

impl PatchPick {
    /// For `cage` and its exact patches (`limit::build(cage)`, the ones uploaded to the GPU).
    /// `None` when the patch count does not match the cage.
    pub fn new(cage: &Cage, ctrl: Vec<PatchCtrl>) -> Option<Self> {
        if ctrl.len() != cage.quads.len() {
            return None;
        }
        let size = cage.quads.iter().map(|&q| patch_scale(&cage.pos, q)).collect();
        Some(Self { ctrl, graph: PatchGraph::new(&cage.quads), size })
    }

    pub fn patch_count(&self) -> usize {
        self.ctrl.len()
    }

    /// How far `patch`'s height tile moves the surface at `uv`: the height times the patch's size along the surface
    /// normal, as the shaders draw it. Zero without a tile, for a patch that does not exist and where the patch has
    /// no normal (degenerate).
    pub fn offset(&self, store: &DispStore, patch: u32, uv: [f32; 2]) -> Vec3 {
        let (Some(c), Some(&size)) = (self.ctrl.get(patch as usize), self.size.get(patch as usize)) else { return Vec3::ZERO };
        let height = store.sample(patch, uv);
        if height == 0.0 {
            return Vec3::ZERO;
        }
        let (_, du, dv) = eval_derivs(c, uv[0] as f64, uv[1] as f64);
        du.cross(dv).try_normalize().map_or(Vec3::ZERO, |n| n.as_vec3() * (height * size))
    }

    /// Where a ray meets the base surface (the patch id is the `DispStore` id).
    pub fn pick(&self, origin: Vec3, dir: Vec3) -> Option<PatchHit> {
        pick_ray(&self.ctrl, origin, dir)
    }

    /// One brush dab along the ray: a round dab of world radius `radius` and world height `height` (negative
    /// digs, along the surface normal) at the first surface point the ray meets, carried into the patches around
    /// it. Returns the hit, or `None` (and changes nothing) when the ray misses or the radius or height is useless.
    pub fn dab(&self, store: &mut DispStore, origin: Vec3, dir: Vec3, radius: f32, height: f32) -> Option<PatchHit> {
        self.dab_with(store, origin, dir, |_| (radius, height))
    }

    /// [`dab`](Self::dab) where the world `(radius, height)` is worked out from the hit (a brush whose size is
    /// given in screen pixels needs the hit's distance first).
    pub fn dab_with(&self, store: &mut DispStore, origin: Vec3, dir: Vec3, size_at: impl FnOnce(&PatchHit) -> (f32, f32)) -> Option<PatchHit> {
        let hit = self.pick(origin, dir)?;
        let (radius, height) = size_at(&hit);
        if !(radius > 0.0) || !radius.is_finite() || height == 0.0 || !height.is_finite() {
            return None;
        }
        let size = &self.size;
        stamp_across_with(store, &self.graph, hit.patch, hit.uv, &|p| radius / size[p as usize], &|p| height / size[p as usize]);
        Some(hit)
    }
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

    #[test]
    fn patch_scale_matches_the_shader_definition() {
        let pos = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 0.5), Vec3::new(0.0, 3.0, 0.5)];
        // d0 = |p2 - p0| = (2, 3, 0.5), d1 = |p3 - p1| = (2, 3, 0.5): the longest component is 3.
        assert!((patch_scale(&pos, [0, 1, 2, 3]) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn a_ray_dab_puts_the_world_height_on_the_hit_and_the_neighbours() {
        let (cage, patches) = sphere();
        let pick = PatchPick::new(&cage, patches).unwrap();
        assert_eq!(pick.patch_count(), 96);
        let mut store = DispStore::new();
        // From +x at the sphere's middle: a dab of world radius 0.3 and height 0.02.
        let hit = pick.dab(&mut store, Vec3::new(5.0, 0.0, 0.0), Vec3::NEG_X, 0.3, 0.02).expect("hits");
        let size = patch_scale(&cage.pos, cage.quads[hit.patch as usize]);
        let at_hit = store.sample(hit.patch, hit.uv);
        assert!((at_hit - 0.02 / size).abs() < 0.03 * 0.02 / size, "{at_hit} vs {}", 0.02 / size);
        assert!(store.len() >= 2, "a radius of 0.3 on patches about 0.5 wide reaches the neighbours");
        // In world units the height is the same everywhere the dab is at full strength: every
        // patch's tile max times that patch's size is at most the world height.
        for (p, t) in store.uploads() {
            let top = t.iter().fold(0.0f32, |m, h| m.max(*h));
            assert!(top * patch_scale(&cage.pos, cage.quads[p as usize]) <= 0.02 * 1.0001, "patch {p}");
        }
        // Digging subtracts it again.
        pick.dab(&mut store, Vec3::new(5.0, 0.0, 0.0), Vec3::NEG_X, 0.3, -0.02).unwrap();
        assert!(store.uploads().iter().all(|(_, t)| t.iter().all(|h| h.abs() < 1e-6)));
    }

    #[test]
    fn a_ray_dab_that_misses_or_is_useless_changes_nothing() {
        let (cage, patches) = sphere();
        let pick = PatchPick::new(&cage, patches.clone()).unwrap();
        let mut store = DispStore::new();
        assert!(pick.dab(&mut store, Vec3::new(5.0, 3.0, 0.0), Vec3::NEG_X, 0.3, 0.02).is_none());
        for (r, h) in [(0.0, 0.02), (-1.0, 0.02), (f32::NAN, 0.02), (0.3, 0.0), (0.3, f32::INFINITY)] {
            assert!(pick.dab(&mut store, Vec3::new(5.0, 0.0, 0.0), Vec3::NEG_X, r, h).is_none(), "{r} {h}");
        }
        assert!(store.is_empty());
        // Patches that do not belong to the cage are refused.
        assert!(PatchPick::new(&cage, patches[..10].to_vec()).is_none());
    }

    /// Silhouette pixels of the left and right half of a render from +y (so +x is one side of the picture).
    fn halves(r: &mut crate::PatchRenderer, gc: &crate::GpuCage, view: &crate::PatchView) -> (i64, i64) {
        let params = crate::PatchParams { occlusion: false, ..Default::default() };
        let f = r.render(gc, view, &params, 160, 160);
        let (mut l, mut rt) = (0i64, 0i64);
        for y in 0..f.height as usize {
            for x in 0..f.width as usize {
                let i = y * f.width as usize + x;
                if (0..3).any(|k| (f.rgba[i * 4 + k] as f32 - params.background[k] * 255.0).abs() > 2.0) {
                    if x < f.width as usize / 2 { l += 1 } else { rt += 1 }
                }
            }
        }
        (l, rt)
    }

    #[test]
    fn a_stroke_from_ray_to_gpu_swells_the_surface_where_it_was_aimed() {
        use crate::{PatchRenderer, PatchView};
        let Ok(mut r) = PatchRenderer::new() else {
            eprintln!("skipping GPU test: no adapter");
            return;
        };
        // The app's default object, refined the way the app's cage is, and fitted once like `multires_stroke` needs.
        let m = forge_geometry::quad_sphere(1.0, 2).to_mesh(None).unwrap();
        let cage = Cage::from_mesh(&m).unwrap().refine_to(100).unwrap();
        let ctrl = limit::build(&cage).unwrap();
        let pick = PatchPick::new(&cage, ctrl.clone()).unwrap();
        let mut gc = r.upload_exact(&cage, Some(ctrl)).unwrap();
        let view = PatchView::looking_at(Vec3::new(0.0, 6.0, 1.0), Vec3::ZERO);
        let (l0, r0) = halves(&mut r, &gc, &view);
        assert!(l0 > 500 && r0 > 500, "baseline {l0}/{r0}");

        // Aim a few dabs at the +x side (a ray along -x at height 0, a little above and below).
        let mut store = DispStore::new();
        for z in [-0.1f32, 0.0, 0.1] {
            assert!(pick.dab(&mut store, Vec3::new(6.0, 0.0, z), Vec3::NEG_X, 0.35, 0.25).is_some());
        }
        r.set_displacement(&mut gc, &store.uploads()).unwrap();
        let (l1, r1) = halves(&mut r, &gc, &view);
        let (grown, other) = if r1 - r0 > l1 - l0 { (r1 - r0, l1 - l0) } else { (l1 - l0, r1 - r0) };
        assert!(grown > 40, "the dabbed side must swell: {l0}/{r0} -> {l1}/{r1}");
        assert!(other.abs() * 10 <= grown, "the other side must stay put: {l0}/{r0} -> {l1}/{r1}");

        // Digging the same amount back flattens it to the start again (within a pixel or two).
        for z in [-0.1f32, 0.0, 0.1] {
            pick.dab(&mut store, Vec3::new(6.0, 0.0, z), Vec3::NEG_X, 0.35, -0.25).unwrap();
        }
        r.set_displacement(&mut gc, &store.uploads()).unwrap();
        let (l2, r2) = halves(&mut r, &gc, &view);
        assert!((l2 - l0).abs() <= 3 && (r2 - r0).abs() <= 3, "{l0}/{r0} -> {l2}/{r2}");
    }
}
