//! The default object: a quad sphere. A cube is subdivided (every face split into quads around its
//! middle) and every point is then pushed onto a sphere, so it is perfectly round and every face is a quad
//! (Blender's "cube, subdivide, To Sphere"). Headless and tested.

use std::collections::HashMap;

use crate::edit_ops::EditMesh;

type V3 = [f32; 3];

impl EditMesh {
    /// One level of linear subdivision: every n-gon becomes n quads around a new point in its middle, every
    /// edge gets a new point at its middle (shared by both faces). Winding is kept, so a closed outward
    /// mesh stays closed and outward. Creases are not carried over (the result starts crease free).
    pub fn subdivide_linear(&self) -> EditMesh {
        let n = self.pos.len();
        let mut pos = self.pos.clone();
        let mut mid: HashMap<(usize, usize), usize> = HashMap::new();
        let mut faces = Vec::new();
        for f in &self.faces {
            if f.len() < 3 || f.iter().any(|v| *v >= n) {
                continue;
            }
            let l = f.len();
            let mut c = [0.0_f32; 3];
            for v in f {
                for (k, ck) in c.iter_mut().enumerate() {
                    *ck += self.pos[*v][k] / l as f32;
                }
            }
            pos.push(c);
            let centre = pos.len() - 1;
            let mut edge_pt = |a: usize, b: usize, pos: &mut Vec<V3>| -> usize {
                *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (pa, pb) = (self.pos[a], self.pos[b]);
                    pos.push([(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0, (pa[2] + pb[2]) / 2.0]);
                    pos.len() - 1
                })
            };
            for k in 0..l {
                let (prev, cur, next) = (f[(k + l - 1) % l], f[k], f[(k + 1) % l]);
                let m_next = edge_pt(cur, next, &mut pos);
                let m_prev = edge_pt(prev, cur, &mut pos);
                faces.push(vec![cur, m_next, centre, m_prev]);
            }
        }
        EditMesh::new(pos, faces)
    }

    /// Pushes every point onto the sphere of `radius` around `centre` (each point keeps its direction from the centre).
    /// A point exactly at the centre is left alone.
    pub fn to_sphere(&mut self, centre: V3, radius: f32) {
        for p in &mut self.pos {
            let d = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > 1e-12 {
                *p = [centre[0] + d[0] / l * radius, centre[1] + d[1] / l * radius, centre[2] + d[2] / l * radius];
            }
        }
    }
}

/// The unit cube (corners at +-1) with `levels` linear subdivisions applied, then pushed onto the sphere
/// of `radius` around the origin. `levels = 2` is the default object (98 points, 96 quads); level 1 is 26 points, 24 quads. Faces wound
/// counter-clockwise seen from outside.
pub fn quad_sphere(radius: f32, levels: u32) -> EditMesh {
    let pos = vec![[-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.], [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.]];
    let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
    let mut m = EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect());
    for _ in 0..levels {
        m = m.subdivide_linear();
    }
    m.to_sphere([0.0; 3], radius);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn level_one_is_26_points_24_quads_closed() {
        let m = quad_sphere(1.0, 1);
        assert_eq!((m.pos.len(), m.faces.len()), (26, 24));
        assert!(m.faces.iter().all(|f| f.len() == 4), "every face is a quad");
        let mut dir: HashSet<(usize, usize)> = HashSet::new();
        for f in &m.faces {
            for k in 0..4 {
                assert!(dir.insert((f[k], f[(k + 1) % 4])), "an edge is walked twice the same way");
            }
        }
        assert!(dir.iter().all(|(a, b)| dir.contains(&(*b, *a))), "closed, consistently wound");
        assert_eq!(m.pos.len() as i64 - (dir.len() / 2) as i64 + m.faces.len() as i64, 2, "Euler 2");
    }

    #[test]
    fn every_point_is_exactly_on_the_sphere_and_faces_point_outward() {
        for (r, lv) in [(1.0, 1), (2.5, 1), (1.0, 2)] {
            let m = quad_sphere(r, lv);
            for p in &m.pos {
                let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                assert!((l - r).abs() < 1e-5, "point at {l}, wanted {r}");
            }
            for f in &m.faces {
                let (a, b, c) = (m.pos[f[0]], m.pos[f[1]], m.pos[f[2]]);
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                assert!(n[0] * a[0] + n[1] * a[1] + n[2] * a[2] > 0.0, "face {f:?} points inwards");
            }
        }
    }

    #[test]
    fn the_sphere_is_symmetric_so_it_is_round_not_a_squashed_cube() {
        let m = quad_sphere(1.0, 1);
        let sum = m.pos.iter().fold([0.0_f32; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
        assert!(sum.iter().all(|c| c.abs() < 1e-4), "centred on the origin: {sum:?}");
        let ax = m.pos.iter().filter(|p| p[0].abs() > 0.99).count();
        let ay = m.pos.iter().filter(|p| p[1].abs() > 0.99).count();
        assert_eq!(ax, ay, "x and y look the same");
    }
}
