//! Numbers and baking behind the Multiresolution modifier (ZBrush style: SDiv, Divide, Del Higher, Del Lower, Apply).
//!
//! A multires level is one more subdivision of the cage. On screen the GPU patch surface draws any level up to
//! [`MAX_SDIV`] without ever building those polygons (only what the camera sees is generated), so the polygon
//! count can be far past what memory could hold: [`polygons_at`] counts in `f64` for that reason. Baking
//! (Apply, Del Lower) does build the polygons on the CPU, so it is refused above a face limit.
//! Creases are never used here: a Multiresolution is the plain smooth surface.

use std::collections::HashMap;
use std::fmt;

use glam::Vec3;

use crate::brush::PatchPick;
use crate::cage::subdivide_creased;
use crate::displacement::DispStore;
use crate::renderer::SHADER_MAX_LEVEL;

/// Deepest SDiv the shaders can resolve (24 quadtree levels). 4^24 is 2.8e14 polygons per patch. The renderer's quadtree node
/// queue draws down to it (only the tiles the camera needs, so the count is a label, not a cost): see [`drawable_sdiv`].
pub const MAX_SDIV: u32 = SHADER_MAX_LEVEL;

/// Why a bake did not happen.
#[derive(Debug, Clone, PartialEq)]
pub enum BakeError {
    /// The mesh has no usable face.
    Empty,
    /// The result would have this many faces, more than the limit.
    TooMany { faces: f64, limit: usize },
}

impl fmt::Display for BakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BakeError::Empty => write!(f, "the mesh has no faces"),
            BakeError::TooMany { faces, limit } => write!(f, "{} polygons is more than the {} that can be built (lower SDiv)", crate::short_count(*faces), crate::short_count(*limit as f64)),
        }
    }
}

/// Faces of the cage with 3+ corners; smaller ones are ignored, as the subdivision ignores them.
fn usable(faces: &[Vec<usize>]) -> impl Iterator<Item = &Vec<usize>> {
    faces.iter().filter(|f| f.len() >= 3)
}

/// Polygons (quads) of the surface at SDiv `level`: a first step turns every face into one quad per corner, each further step
/// makes four. Level 0 is the cage itself. `f64`, so a trillion and beyond count exactly enough to read.
pub fn polygons_at(faces: &[Vec<usize>], level: u32) -> f64 {
    let n = usable(faces).count() as f64;
    if level == 0 {
        return n;
    }
    let first: f64 = if usable(faces).all(|f| f.len() == 4) { n } else { usable(faces).map(|f| f.len() as f64).sum() };
    first * 4f64.powi(level as i32 - 1) * if usable(faces).all(|f| f.len() == 4) { 4.0 } else { 1.0 }
}

/// Steps the GPU cage takes before the tiles: `(up front, refinements)`, such that the cage has at least `patches` patches
/// (one step first when a face is not a quad, then refinements until `patches` is reached).
fn cage_steps(faces: &[Vec<usize>], patches: usize) -> (u32, u32, usize) {
    let all_quads = usable(faces).all(|f| f.len() == 4);
    let first: usize = if all_quads { usable(faces).count() } else { usable(faces).map(|f| f.len()).sum() };
    let mut have = first.max(1);
    let mut steps = 0u32;
    while have < patches && steps < 32 {
        have = have.saturating_mul(4);
        steps += 1;
    }
    (u32::from(!all_quads), steps, have)
}

/// Patches of the GPU cage built from `faces` (the app refines a small cage to at least 100 patches).
pub fn gpu_patches(faces: &[Vec<usize>]) -> usize {
    cage_steps(faces, 100).2
}

/// Deepest SDiv that is really drawn for this cage: the refined cage plus the renderer's `SHADER_MAX_LEVEL` quadtree levels,
/// which is always [`MAX_SDIV`] (the node queue draws every level the shaders resolve; before it, tiles stopped at `TILE_LEVEL`).
pub fn drawable_sdiv(faces: &[Vec<usize>]) -> u32 {
    let (up_front, steps, _) = cage_steps(faces, 100);
    (up_front + steps + SHADER_MAX_LEVEL).min(MAX_SDIV)
}

/// The `lmax` (tile splits per patch) that shows SDiv `sdiv` of a cage whose face list is `faces` when the GPU cage in use has
/// `patches` patches: the cage was subdivided once more for every factor 4 over its first quads (and once up front when it
/// has a face that is not a quad), so the tiles only have to make up the rest. Never above [`MAX_SDIV`]; a cage that is already
/// finer than `sdiv` (a small cage is refined first) gives 0, the finest the surface can stay coarse.
pub fn lmax_for(faces: &[Vec<usize>], patches: usize, sdiv: u32) -> u32 {
    let (up_front, steps, _) = cage_steps(faces, patches);
    sdiv.saturating_sub(up_front + steps).min(MAX_SDIV)
}

/// The cage subdivided `levels` times (plain Catmull-Clark, no creases), as points and quads, or why not.
/// `max_faces` bounds the result before any work is done.
pub fn bake(pos: &[[f32; 3]], faces: &[Vec<usize>], levels: u32, max_faces: usize) -> Result<(Vec<[f32; 3]>, Vec<Vec<usize>>), BakeError> {
    if usable(faces).next().is_none() {
        return Err(BakeError::Empty);
    }
    let want = polygons_at(faces, levels);
    if want > max_faces as f64 {
        return Err(BakeError::TooMany { faces: want, limit: max_faces });
    }
    let mut p: Vec<Vec3> = pos.iter().map(|v| Vec3::from(*v)).collect();
    let mut f: Vec<Vec<u32>> = usable(faces).map(|f| f.iter().map(|&i| i as u32).collect()).collect();
    let none = HashMap::new();
    for _ in 0..levels {
        let (np, nq, _) = subdivide_creased(&p, &f, &none);
        p = np;
        f = nq.iter().map(|q| q.to_vec()).collect();
    }
    Ok((p.iter().map(|v| v.to_array()).collect(), f.iter().map(|q| q.iter().map(|&i| i as usize).collect()).collect()))
}

/// For each point of [`bake`]`(pos, faces, levels, ..)` (same order): the cage patches it lies on, with its uv in each.
/// `patches` is the patch count of the GPU cage built from `faces` (no creases): the first quads refined until there
/// are enough. A point on a seam lies on several patches. `None` when `patches` is not such a count.
///
/// It relies on how one subdivision step numbers its output: old points keep their index, and the four children of
/// quad `f` are quads `4f + corner`, each starting at that corner of the parent.
fn locate(faces: &[Vec<usize>], levels: u32, patches: usize) -> Option<Vec<Vec<(u32, [f32; 2])>>> {
    const CORNER: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let (up_front, steps, have) = cage_steps(faces, patches);
    if usable(faces).next().is_none() || have != patches {
        return None;
    }
    let cage_level = up_front + steps;
    // Work at the finer of the two levels: the baked points are the first points of any finer one.
    let deep = levels.max(cage_level);
    let points = faces.iter().flatten().max().map_or(0, |&i| i + 1);
    let mut p = vec![Vec3::ZERO; points];
    let mut f: Vec<Vec<u32>> = usable(faces).map(|f| f.iter().map(|&i| i as u32).collect()).collect();
    let none = HashMap::new();
    let mut baked = p.len();
    for level in 1..=deep {
        let (np, nq, _) = subdivide_creased(&p, &f, &none);
        p = np;
        f = nq.iter().map(|q| q.to_vec()).collect();
        if level == levels {
            baked = p.len();
        }
    }
    // With no step at all the patches are the faces themselves (all quads, enough of them).
    let k = deep - cage_level;
    let mut out: Vec<Vec<(u32, [f32; 2])>> = vec![vec![]; baked];
    for (fi, quad) in f.iter().enumerate() {
        let patch = (fi >> (2 * k)) as u32;
        // This quad's frame inside its patch: uv = origin + a * x + b * y.
        let (mut origin, mut x, mut y) = ([0.0_f32; 2], [1.0_f32, 0.0], [0.0_f32, 1.0]);
        for step in (0..k).rev() {
            let j = (fi >> (2 * step)) & 3;
            let (at, next, prev) = (CORNER[j], CORNER[(j + 1) % 4], CORNER[(j + 3) % 4]);
            let map = |d: [f32; 2]| [d[0] * x[0] + d[1] * y[0], d[0] * x[1] + d[1] * y[1]];
            let shift = map(at);
            let (nx, ny) = (map([(next[0] - at[0]) * 0.5, (next[1] - at[1]) * 0.5]), map([(prev[0] - at[0]) * 0.5, (prev[1] - at[1]) * 0.5]));
            origin = [origin[0] + shift[0], origin[1] + shift[1]];
            (x, y) = (nx, ny);
        }
        for (c, &v) in quad.iter().enumerate() {
            let Some(uses) = out.get_mut(v as usize) else { continue };
            if uses.iter().any(|u| u.0 == patch) {
                continue;
            }
            let [a, b] = CORNER[c];
            uses.push((patch, [origin[0] + a * x[0] + b * y[0], origin[1] + a * x[1] + b * y[1]]));
        }
    }
    Some(out)
}

/// How far the sculpt tiles move each point of [`bake`]`(pos, faces, levels, ..)` (same order), to be added to the
/// baked points so Apply / Del Lower keep the sculpt. `pick` is the GPU cage's exact patches, built from the same
/// faces in world space with no creases; the offsets are in that space. A point on a seam gets the mean of its
/// patches. Detail finer than the baked level is lost. `None` when `pick` does not belong to these faces.
pub fn sculpt_offsets(faces: &[Vec<usize>], levels: u32, pick: &PatchPick, store: &DispStore) -> Option<Vec<Vec3>> {
    let at = locate(faces, levels, pick.patch_count())?;
    Some(at.iter().map(|uses| uses.iter().map(|&(p, uv)| pick.offset(store, p, uv)).sum::<Vec3>() / uses.len().max(1) as f32).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cage::Cage;
    use crate::limit;

    /// The cage the app renders for `faces`, with its pick data.
    fn gpu_cage(pos: &[[f32; 3]], faces: &[Vec<usize>]) -> (Cage, Vec<limit::PatchCtrl>) {
        let polys: Vec<Vec<u32>> = faces.iter().map(|f| f.iter().map(|&i| i as u32).collect()).collect();
        let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
        let mesh = forge_geometry::Mesh::from_polygons(pos.iter().map(|p| Vec3::from(*p)).collect(), &refs).unwrap();
        let cage = Cage::from_mesh(&mesh).unwrap().refine_to(100).unwrap();
        let ctrl = limit::build(&cage).unwrap();
        (cage, ctrl)
    }

    /// A cube (cage finer than low levels), a sphere (one refinement), and a cube with one side split into triangles.
    fn shapes() -> Vec<(Vec<[f32; 3]>, Vec<Vec<usize>>)> {
        let sphere = forge_geometry::quad_sphere(1.0, 2);
        let (p, f) = cube();
        let mut tri = f.clone();
        let q = tri.remove(0);
        tri.push(vec![q[0], q[1], q[2]]);
        tri.push(vec![q[0], q[2], q[3]]);
        vec![(p.clone(), f), (sphere.pos, sphere.faces), (p, tri)]
    }

    #[test]
    fn a_baked_point_is_found_where_it_lies_on_the_cage() {
        for (pos, faces) in shapes() {
            let (cage, ctrl) = gpu_cage(&pos, &faces);
            for levels in 1..=4 {
                let (bp, bf) = bake(&pos, &faces, levels, 100_000).unwrap();
                let at = locate(&faces, levels, cage.patch_count()).unwrap();
                assert_eq!(at.len(), bp.len());
                // A point's limit position is the same on the baked mesh and on the cage patch it is located on.
                let quads: Vec<[u32; 4]> = bf.iter().map(|q| std::array::from_fn(|k| q[k] as u32)).collect();
                let points: Vec<Vec3> = bp.iter().map(|p| Vec3::from(*p)).collect();
                let lim = limit::limit_positions(&points, &quads);
                for (v, uses) in at.iter().enumerate() {
                    assert!(!uses.is_empty(), "point {v} is on no patch");
                    for &(p, uv) in uses {
                        let on_cage = limit::eval(&ctrl[p as usize], uv[0], uv[1]);
                        assert!(on_cage.distance(lim[v]) < 0.03, "level {levels} point {v} patch {p} uv {uv:?}: {on_cage:?} vs {:?}", lim[v]);
                    }
                }
            }
        }
    }

    #[test]
    fn a_flat_sculpt_free_store_moves_nothing_and_a_wrong_cage_is_refused() {
        let (pos, faces) = cube();
        let (cage, ctrl) = gpu_cage(&pos, &faces);
        let pick = PatchPick::new(&cage, ctrl).unwrap();
        let off = sculpt_offsets(&faces, 3, &pick, &DispStore::new()).unwrap();
        assert_eq!(off.len(), bake(&pos, &faces, 3, 100_000).unwrap().0.len());
        assert!(off.iter().all(|o| *o == Vec3::ZERO));
        let sphere = forge_geometry::quad_sphere(1.0, 3); // 384 quads: 384 patches fit it
        assert!(locate(&sphere.faces, 1, 383).is_none());
        assert!(locate(&[], 1, 6).is_none());
    }

    #[test]
    fn a_dab_is_baked_outwards_where_it_was_made_and_nowhere_else() {
        let m = forge_geometry::quad_sphere(1.0, 2);
        let (cage, ctrl) = gpu_cage(&m.pos, &m.faces);
        let pick = PatchPick::new(&cage, ctrl).unwrap();
        let mut store = DispStore::new();
        let hit = pick.dab(&mut store, Vec3::new(0.1, 0.07, 4.0), -Vec3::Z, 0.3, 0.1).unwrap();
        let level = 4;
        let (bp, _) = bake(&m.pos, &m.faces, level, 100_000).unwrap();
        let off = sculpt_offsets(&m.faces, level, &pick, &store).unwrap();
        let mut peak = 0.0_f32;
        for (p, o) in bp.iter().zip(&off) {
            let p = Vec3::from(*p);
            if p.distance(hit.point) > 0.45 {
                assert!(o.length() < 1e-6, "moved far from the dab: {p:?} by {o:?}");
            } else if o.length() > 1e-4 {
                assert!(o.dot(p.normalize()) > 0.9 * o.length(), "not outwards: {p:?} by {o:?}");
            }
            peak = peak.max(o.length());
        }
        assert!((0.07..0.11).contains(&peak), "peak {peak} for a dab of height 0.1");
    }

    fn cube() -> (Vec<[f32; 3]>, Vec<Vec<usize>>) {
        let m = forge_geometry::quad_sphere(1.0, 0);
        (m.pos, m.faces)
    }

    #[test]
    fn counts_follow_four_to_the_level() {
        let (_, f) = cube();
        assert_eq!(f.len(), 6);
        assert_eq!(polygons_at(&f, 0), 6.0);
        assert_eq!(polygons_at(&f, 1), 24.0);
        assert_eq!(polygons_at(&f, 3), 6.0 * 64.0);
        // A trillion polygons is a few levels of a small cage: 96 quads at SDiv 17 is about 1.6e12.
        let sphere = forge_geometry::quad_sphere(1.0, 2);
        assert_eq!(sphere.faces.len(), 96);
        assert!(polygons_at(&sphere.faces, 17) > 1e12);
        assert!(polygons_at(&sphere.faces, MAX_SDIV).is_finite());
    }

    #[test]
    fn a_triangle_cage_gets_one_quad_per_corner_first() {
        let faces = vec![vec![0, 1, 2], vec![0, 2, 3]];
        assert_eq!(polygons_at(&faces, 1), 6.0);
        assert_eq!(polygons_at(&faces, 2), 24.0);
        let pos = vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
        let (_, q) = bake(&pos, &faces, 2, 1000).unwrap();
        assert_eq!(q.len(), 24);
        assert!(q.iter().all(|f| f.len() == 4));
    }

    #[test]
    fn bake_matches_the_count_and_stays_finite() {
        let (p, f) = cube();
        for level in 1..=3 {
            let (np, nf) = bake(&p, &f, level, 100_000).unwrap();
            assert_eq!(nf.len() as f64, polygons_at(&f, level));
            // Closed quad mesh: V - E + F = 2 with E = 2F.
            assert_eq!(np.len() as i64, nf.len() as i64 + 2);
            assert!(np.iter().flatten().all(|x| x.is_finite()));
            assert!(nf.iter().flatten().all(|&i| i < np.len()));
        }
    }

    #[test]
    fn bake_is_refused_before_any_work_when_too_big() {
        let (p, f) = cube();
        assert_eq!(bake(&p, &f, 20, 1000), Err(BakeError::TooMany { faces: polygons_at(&f, 20), limit: 1000 }));
        assert_eq!(bake(&p, &[], 1, 10), Err(BakeError::Empty));
        assert!(bake(&p, &f, 20, 1000).unwrap_err().to_string().contains("trillion"));
    }

    #[test]
    fn lmax_makes_up_the_levels_the_cage_already_has() {
        let sphere = forge_geometry::quad_sphere(1.0, 2); // 96 quads, refined once to 384 for the surface
        let f = &sphere.faces;
        // patches x 4^lmax must be the polygons of that SDiv.
        for sdiv in 1..=10 {
            let l = lmax_for(f, 384, sdiv);
            assert_eq!(384.0 * 4f64.powi(l as i32), polygons_at(f, sdiv).max(384.0), "sdiv {sdiv}");
        }
        assert_eq!(lmax_for(f, 96, 3), 3);
        assert_eq!(lmax_for(f, 384, 1), 0);
        // A cube cage (6 quads) refined three times to 384.
        let (_, c) = cube();
        assert_eq!(lmax_for(&c, 384, 5), 2);
        // A triangle cage has its up-front step: 2 triangles -> 6 quads at SDiv 1.
        let t = vec![vec![0, 1, 2], vec![0, 2, 3]];
        assert_eq!(lmax_for(&t, 6, 1), 0);
        assert_eq!(lmax_for(&t, 6, 4), 3);
        assert_eq!(lmax_for(f, 384, 99), MAX_SDIV);
    }

    #[test]
    fn divide_goes_to_the_deepest_level_the_shaders_resolve() {
        // 96 quads are refined once (384 patches); the node queue then draws every level up to the shaders' 24.
        let sphere = forge_geometry::quad_sphere(1.0, 2);
        assert_eq!(gpu_patches(&sphere.faces), 384);
        assert_eq!(drawable_sdiv(&sphere.faces), MAX_SDIV);
        assert_eq!(polygons_at(&sphere.faces, 10), 96.0 * 4f64.powi(10));
        // A cube is refined three times first; the same limit.
        let (_, c) = cube();
        assert_eq!(gpu_patches(&c), 384);
        assert_eq!(drawable_sdiv(&c), MAX_SDIV);
        // The tiles make up whatever the cage did not: SDiv 24 of the sphere is 23 quadtree levels per patch, within the limit.
        assert_eq!(lmax_for(&sphere.faces, 384, MAX_SDIV), MAX_SDIV - 1);
    }

    #[test]
    fn the_surface_is_smooth_and_creaseless() {
        // The plain smooth surface of a cube is a rounded blob inside the cube.
        let (p, f) = cube();
        let (np, _) = bake(&p, &f, 3, 100_000).unwrap();
        let max = np.iter().map(|v| Vec3::from(*v).length()).fold(0.0, f32::max);
        assert!(max < 3f32.sqrt() * 0.95, "corners are pulled in, got {max}");
    }
}
