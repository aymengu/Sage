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

use crate::cage::subdivide_creased;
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

#[cfg(test)]
mod tests {
    use super::*;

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
