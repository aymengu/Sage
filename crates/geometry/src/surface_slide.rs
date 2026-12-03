//! Surface Slide: the picked points follow the mouse over the mesh's own surface instead of along its
//! edges (the second constraint of the slide tool; Alt switches to it). Headless and tested.
//!
//! The mesh the tool started with is the surface. For every picked point the mouse's screen movement is
//! turned into a step in the tangent plane at the point (solved from the screen projection, so the
//! point follows the mouse under any camera) and then snapped back to the nearest spot on the surface.
//! A few rounds converge, also around corners and over curved surfaces.

use crate::edit_ops::EditMesh;

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-20 { mul(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

/// The point of triangle `abc` nearest to `p` (Ericson, Real-Time Collision Detection).
fn closest_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, mul(sub(c, b), w));
    }
    let denom = 1.0 / (va + vb + vc);
    add(a, add(mul(ab, vb * denom), mul(ac, vc * denom)))
}

impl EditMesh {
    /// The spot of this mesh's surface nearest to `p`, and the outward normal (from the winding) of the
    /// triangle it lies on. Faces are fan-triangulated. `None` for a mesh without faces.
    pub fn closest_on_surface(&self, p: V3) -> Option<(V3, V3)> {
        let n = self.pos.len();
        let mut best: Option<(f32, V3, V3)> = None;
        for f in &self.faces {
            if f.len() < 3 || f.iter().any(|v| *v >= n) {
                continue;
            }
            for k in 1..f.len() - 1 {
                let (a, b, c) = (self.pos[f[0]], self.pos[f[k]], self.pos[f[k + 1]]);
                let q = closest_on_triangle(p, a, b, c);
                let d = sub(p, q);
                let d2 = dot(d, d);
                if best.is_none_or(|x| d2 < x.0) {
                    best = Some((d2, q, unit(cross(sub(b, a), sub(c, a)))));
                }
            }
        }
        best.map(|x| (x.1, x.2))
    }

    /// Surface Slide: where the points `verts` end up when the mouse has moved by `delta` screen units.
    /// `project` maps a point of this mesh to the screen (`None` = behind the camera). Every point is
    /// kept on the surface of THIS mesh (so call it on the mesh the tool started with) and tries to stay
    /// under the same screen movement. A point whose tangent plane is seen edge-on stays where the last
    /// good round put it. Returns `(vertex, new position)` for every listed vertex, in order; with a zero
    /// delta, or a point that cannot be projected, the point stays where it is.
    pub fn surface_slide(&self, verts: &[usize], delta: [f32; 2], project: impl Fn(V3) -> Option<[f32; 2]>) -> Vec<(usize, V3)> {
        let extent = self
            .pos
            .iter()
            .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])], [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])]));
        let size = if self.pos.is_empty() { 1.0 } else { (0..3).map(|k| extent.1[k] - extent.0[k]).fold(0.0_f32, f32::max).max(1e-6) };
        let eps = 0.01 * size;
        let mut out = Vec::with_capacity(verts.len());
        for &v in verts {
            let Some(&p0) = self.pos.get(v) else { continue };
            out.push((v, self.slide_one(p0, delta, eps, size, &project)));
        }
        out
    }

    fn slide_one(&self, p0: V3, delta: [f32; 2], eps: f32, size: f32, project: &impl Fn(V3) -> Option<[f32; 2]>) -> V3 {
        if delta[0] == 0.0 && delta[1] == 0.0 {
            return p0;
        }
        let Some(s_start) = project(p0) else { return p0 };
        let target = [s_start[0] + delta[0], s_start[1] + delta[1]];
        let Some((mut p, mut nrm)) = self.closest_on_surface(p0) else { return p0 };
        for _ in 0..6 {
            let helper = if nrm[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
            let t1 = unit(cross(nrm, helper));
            let t2 = cross(nrm, t1);
            let (Some(s0), Some(s1), Some(s2)) = (project(p), project(add(p, mul(t1, eps))), project(add(p, mul(t2, eps)))) else { break };
            let j1 = [(s1[0] - s0[0]) / eps, (s1[1] - s0[1]) / eps];
            let j2 = [(s2[0] - s0[0]) / eps, (s2[1] - s0[1]) / eps];
            let err = [target[0] - s0[0], target[1] - s0[1]];
            if err[0].abs() + err[1].abs() < 1e-3 {
                break;
            }
            let det = j1[0] * j2[1] - j1[1] * j2[0];
            let (l1, l2) = (j1[0].hypot(j1[1]), j2[0].hypot(j2[1]));
            if det.abs() < 0.1 * l1 * l2 || l1 < 1e-9 || l2 < 1e-9 {
                break; // the surface is seen edge-on here: the mouse cannot say where to go
            }
            let a = (err[0] * j2[1] - err[1] * j2[0]) / det;
            let b = (j1[0] * err[1] - j1[1] * err[0]) / det;
            let step = a.hypot(b);
            let k = if step > 0.5 * size { 0.5 * size / step } else { 1.0 };
            let q = add(p, add(mul(t1, a * k), mul(t2, b * k)));
            let Some((np, nn)) = self.closest_on_surface(q) else { break };
            p = np;
            nrm = nn;
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad_sphere::quad_sphere;

    fn cube() -> EditMesh {
        let pos = vec![[-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.], [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.]];
        let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
        EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect())
    }
    /// Looking straight down -z: the screen is x / y, 100 units per world unit.
    fn top(p: V3) -> Option<[f32; 2]> {
        Some([p[0] * 100.0, -p[1] * 100.0])
    }
    fn dist_to_surface(m: &EditMesh, p: V3) -> f32 {
        let (q, _) = m.closest_on_surface(p).unwrap();
        let d = sub(p, q);
        dot(d, d).sqrt()
    }

    #[test]
    fn closest_point_on_a_cube_face_and_its_normal() {
        let (q, n) = cube().closest_on_surface([0.3, -0.4, 5.0]).unwrap();
        assert!(sub(q, [0.3, -0.4, 1.0]).iter().all(|c| c.abs() < 1e-5), "{q:?}");
        assert!(sub(n, [0.0, 0.0, 1.0]).iter().all(|c| c.abs() < 1e-5), "{n:?}");
    }

    #[test]
    fn a_point_on_a_flat_face_follows_the_mouse() {
        let mut m = cube();
        m.pos.push([0.0, 0.0, 1.0]); // loose point on the top face (not part of any face)
        let v = m.pos.len() - 1;
        let r = m.surface_slide(&[v], [30.0, -20.0], top);
        let p = r[0].1;
        assert!((p[0] - 0.3).abs() < 1e-3 && (p[1] - 0.2).abs() < 1e-3 && (p[2] - 1.0).abs() < 1e-4, "{p:?}");
    }

    #[test]
    fn zero_movement_changes_nothing() {
        let m = cube();
        let r = m.surface_slide(&[6, 7], [0.0, 0.0], top);
        assert_eq!(r, vec![(6, m.pos[6]), (7, m.pos[7])]);
    }

    #[test]
    fn a_point_slides_over_a_curve_and_stays_on_the_surface() {
        let m = quad_sphere(1.0, 2);
        let v = (0..m.pos.len()).max_by(|a, b| m.pos[*a][2].total_cmp(&m.pos[*b][2])).unwrap();
        for d in [[20.0, 0.0], [0.0, 35.0], [-45.0, -45.0], [70.0, 10.0]] {
            let (_, p) = m.surface_slide(&[v], d, top)[0];
            assert!(dist_to_surface(&m, p) < 1e-4, "left the surface at {p:?}");
            assert!(p[2] > 0.0, "still on the upper side");
            assert!(d[0] == 0.0 || (p[0] - m.pos[v][0]) * d[0] > 0.0, "moved the way the mouse moved");
        }
    }

    #[test]
    fn a_point_goes_round_a_corner_instead_of_through_the_cube() {
        let mut m = cube();
        m.pos.push([0.9, 0.0, 1.0]);
        let v = m.pos.len() - 1;
        let (_, p) = m.surface_slide(&[v], [60.0, 0.0], top)[0];
        assert!(dist_to_surface(&m, p) < 1e-4, "{p:?}");
        assert!(p[0] > 0.95, "it reached the edge region: {p:?}");
    }

    #[test]
    fn two_points_move_together() {
        let mut m = cube();
        m.pos.push([-0.5, 0.0, 1.0]);
        m.pos.push([0.5, 0.0, 1.0]);
        let (a, b) = (m.pos.len() - 2, m.pos.len() - 1);
        let r = m.surface_slide(&[a, b], [0.0, -25.0], top);
        assert!((r[0].1[1] - 0.25).abs() < 1e-3 && (r[1].1[1] - 0.25).abs() < 1e-3, "{r:?}");
        assert!((r[1].1[0] - r[0].1[0] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn an_edge_on_surface_does_not_throw_the_point_away() {
        let mut m = cube();
        m.pos.push([1.0, 0.0, 0.0]); // on the +x wall, seen edge-on from the top
        let v = m.pos.len() - 1;
        let (_, p) = m.surface_slide(&[v], [0.0, -30.0], top)[0];
        assert!(dist_to_surface(&m, p) < 1e-4 && p.iter().all(|c| c.is_finite()), "{p:?}");
    }
}
