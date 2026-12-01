//! A procedural "test world" for showing off the patch surface: a large closed block of land
//! (mountain in the middle, hills around it) made of `6 * n * n` quads, so a small cage holds a
//! lot of surface that the patch renderer can zoom into at ever finer detail.
//!
//! The mesh is a subdivided cube. Every lattice point `(ix, iy, iz)` of the cube surface sits at
//! `x, y` over `-half..half` and a height that blends from the flat base (`-depth`) up to the
//! terrain height at the top, so the walls are straight skirts and the bottom is flat. All faces
//! are wound outward, which the patch cage and its culling rely on.

use std::collections::HashMap;

use glam::Vec3;

use crate::mesh::Mesh;

/// Terrain height at `(x, y)` for a block of half-width `half`: a central mountain over a few
/// octaves of rolling hills. Smooth, deterministic, never below 0.8.
pub fn terrain_height(x: f32, y: f32, half: f32) -> f32 {
    let (u, v) = (x / half, y / half);
    let mut hills = 0.0;
    let mut amp = 1.0;
    let mut freq = 1.0;
    for k in 0..3 {
        let ph = k as f32 * 1.7;
        hills += amp * ((freq * u * 3.1 + ph).sin() * (freq * v * 2.7 + ph * 1.35).cos() + 0.5 * (freq * (u + v) * 2.0 - ph).sin());
        amp *= 0.5;
        freq *= 2.0;
    }
    let mountain = 11.0 * (-(u * u + v * v) * 3.5).exp();
    (4.0 + 1.6 * hills + mountain).max(0.8)
}

/// The test world: `6 * n * n` quads, `6 * n * n + 2` points, closed and outward wound.
/// `half` is the half-width in world units, `depth` how far the base lies below `z = 0`.
pub fn test_world(n: usize, half: f32, depth: f32) -> Mesh {
    let n = n.max(2);
    let mut index: HashMap<[u32; 3], u32> = HashMap::new();
    let mut positions: Vec<Vec3> = Vec::new();
    let mut point = |c: [u32; 3]| -> u32 {
        *index.entry(c).or_insert_with(|| {
            let x = (c[0] as f32 / n as f32 - 0.5) * 2.0 * half;
            let y = (c[1] as f32 / n as f32 - 0.5) * 2.0 * half;
            let top = terrain_height(x, y, half);
            let z = -depth + (c[2] as f32 / n as f32) * (top + depth);
            positions.push(Vec3::new(x, y, z));
            (positions.len() - 1) as u32
        })
    };

    let mut faces: Vec<[u32; 4]> = Vec::with_capacity(6 * n * n);
    for axis in 0..3usize {
        for sign in [false, true] {
            // u x v points along +axis for the cyclic pair (axis + 1, axis + 2).
            let (ua, va) = ((axis + 1) % 3, (axis + 2) % 3);
            for i in 0..n as u32 {
                for j in 0..n as u32 {
                    let at = |di: u32, dj: u32| {
                        let mut c = [0u32; 3];
                        c[axis] = if sign { n as u32 } else { 0 };
                        c[ua] = i + di;
                        c[va] = j + dj;
                        c
                    };
                    let (p00, p10, p11, p01) = (point(at(0, 0)), point(at(1, 0)), point(at(1, 1)), point(at(0, 1)));
                    // Counter-clockwise seen from outside: +axis as is, -axis reversed.
                    faces.push(if sign { [p00, p10, p11, p01] } else { [p00, p01, p11, p10] });
                }
            }
        }
    }
    let refs: Vec<&[u32]> = faces.iter().map(|f| f.as_slice()).collect();
    Mesh::from_polygons(positions, &refs).expect("test world is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn world() -> Mesh {
        test_world(8, 60.0, 6.0)
    }

    #[test]
    fn counts_match_a_subdivided_cube() {
        let m = world();
        assert_eq!(m.face_count(), 6 * 8 * 8);
        assert_eq!(m.point_count(), 6 * 8 * 8 + 2);
        assert!(m.iter_faces().all(|f| f.len() == 4));
    }

    #[test]
    fn closed_and_consistently_wound() {
        // Closed and consistently oriented: every directed edge appears exactly once and its
        // reverse exactly once.
        let m = world();
        let mut dir: HashMap<(u32, u32), u32> = HashMap::new();
        for f in m.iter_faces() {
            for k in 0..f.len() {
                *dir.entry((f[k], f[(k + 1) % f.len()])).or_default() += 1;
            }
        }
        assert!(dir.values().all(|c| *c == 1), "a directed edge is used twice (inconsistent winding)");
        for (a, b) in dir.keys() {
            assert!(dir.contains_key(&(*b, *a)), "edge {a}-{b} has no partner (open mesh)");
        }
        // Euler characteristic of a sphere.
        let (v, e, f) = (m.point_count() as i64, dir.len() as i64 / 2, m.face_count() as i64);
        assert_eq!(v - e + f, 2);
    }

    #[test]
    fn faces_point_outward() {
        // Signed volume from the divergence theorem is positive only for outward winding.
        let m = world();
        let p = m.positions();
        let mut vol = 0.0f64;
        for f in m.iter_faces() {
            for t in 1..f.len() - 1 {
                let (a, b, c) = (p[f[0] as usize].as_dvec3(), p[f[t] as usize].as_dvec3(), p[f[t + 1] as usize].as_dvec3());
                vol += a.dot(b.cross(c)) / 6.0;
            }
        }
        assert!(vol > 0.0, "volume {vol} is not positive: faces point inward");
    }

    #[test]
    fn terrain_is_above_the_base_and_has_a_mountain() {
        let m = world();
        let (lo, hi) = m.bounds().unwrap();
        assert_eq!(lo.z, -6.0);
        assert!(hi.z > 10.0 && hi.z < 25.0, "peak height {}", hi.z);
        assert!((hi.x - 60.0).abs() < 1e-4 && (lo.x + 60.0).abs() < 1e-4);
        // The peak is near the middle, not at an edge.
        assert!(terrain_height(0.0, 0.0, 60.0) > terrain_height(55.0, 55.0, 60.0) + 4.0);
    }

    #[test]
    fn deterministic() {
        assert_eq!(world().positions(), world().positions());
    }
}
