//! Surface Slide: the picked points follow the mouse over the mesh's own surface instead of along its
//! edges (the second constraint of the slide tool; Alt switches to it). Headless and tested.
//!
//! The picked points slide as ONE rigid shape (an inset / extruded-in panel keeps its depth and outline).
//! The surface is the start mesh without the shape and its walls (a round mesh = the ideal sphere); an
//! anchor under the shape follows the mouse over it (tangent step solved from the screen projection, snapped
//! back, a few rounds) and the shape is turned with it to lie on the surface there.

use std::collections::{HashMap, HashSet};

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
    /// `project` maps a point of this mesh to the screen (`None` = behind the camera). Call it on the mesh
    /// the tool started with. The picked points move **as one shape** (nothing inside it is stretched, an
    /// inset / extruded-in panel keeps its depth and outline): a point under the shape's middle follows the
    /// mouse over the surface AROUND the shape (the picked faces and the walls joined to them are not part of
    /// that surface), and the shape is carried along with it, turned to lie on the surface there. On a
    /// round mesh (a sphere) the surface is the ideal sphere itself, so the shape stays exactly round-on-round.
    /// Returns `(vertex, new position)` for every listed vertex, in order; with a zero delta, or a shape that
    /// cannot be projected, the points stay where they are.
    pub fn surface_slide(&self, verts: &[usize], delta: [f32; 2], project: impl Fn(V3) -> Option<[f32; 2]>) -> Vec<(usize, V3)> {
        let picked: Vec<usize> = verts.iter().copied().filter(|v| *v < self.pos.len()).collect();
        let stay = |picked: &[usize]| picked.iter().map(|v| (*v, self.pos[*v])).collect::<Vec<_>>();
        if picked.is_empty() || (delta[0] == 0.0 && delta[1] == 0.0) {
            return stay(&picked);
        }
        let extent = self
            .pos
            .iter()
            .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])], [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])]));
        let size = (0..3).map(|k| extent.1[k] - extent.0[k]).fold(0.0_f32, f32::max).max(1e-6);
        let eps = 0.01 * size;
        let surf = self.slide_surface(&picked, size);
        let mut centre = [0.0_f32; 3];
        for v in &picked {
            centre = add(centre, mul(self.pos[*v], 1.0 / picked.len() as f32));
        }
        let Some((a0, n0)) = surf.closest(centre) else { return stay(&picked) };
        let Some((a1, n1)) = track_anchor(&surf, a0, n0, delta, eps, size, &project) else { return stay(&picked) };
        let rot = Rot::between(n0, n1);
        picked
            .iter()
            .map(|&v| {
                let p = self.pos[v];
                let q = match surf {
                    // a turn about the sphere's centre keeps every point's height above the sphere
                    Surf::Sphere { c, .. } => add(c, rot.apply(sub(p, c))),
                    Surf::Tris(_) => add(a1, rot.apply(sub(p, a0))),
                };
                (v, q)
            })
            .collect()
    }

    /// The surface the picked shape slides over: the faces that do not touch it (so not the shape, not the
    /// walls of an inset / extrude joined to it). A round mesh gives the ideal sphere; anything else the
    /// faces themselves, with each hole left by the shape closed by a fan so a point can cross it.
    fn slide_surface(&self, picked: &[usize], size: f32) -> Surf {
        let n = self.pos.len();
        let mut is_picked = vec![false; n];
        for v in picked {
            is_picked[*v] = true;
        }
        let ok = |f: &Vec<usize>| f.len() >= 3 && f.iter().all(|v| *v < n);
        let mut base: Vec<&Vec<usize>> = self.faces.iter().filter(|f| ok(f) && !f.iter().any(|v| is_picked[*v])).collect();
        if base.is_empty() {
            base = self.faces.iter().filter(|f| ok(f)).collect(); // the whole mesh is picked: slide over itself
        }
        if let Some((c, r)) = fit_sphere(&self.pos, &base, size) {
            return Surf::Sphere { c, r };
        }
        let mut tris: Vec<[V3; 3]> = Vec::new();
        let mut directed: HashSet<(usize, usize)> = HashSet::new();
        for f in &base {
            for k in 1..f.len() - 1 {
                tris.push([self.pos[f[0]], self.pos[f[k]], self.pos[f[k + 1]]]);
            }
            for k in 0..f.len() {
                directed.insert((f[k], f[(k + 1) % f.len()]));
            }
        }
        let mut whole: HashSet<(usize, usize)> = HashSet::new();
        for f in self.faces.iter().filter(|f| ok(f)) {
            for k in 0..f.len() {
                whole.insert((f[k], f[(k + 1) % f.len()]));
            }
        }
        // hole edges: walked by a kept face, whose neighbour across it was taken out (not a border of the mesh)
        let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
        for &(a, b) in &directed {
            if !directed.contains(&(b, a)) && whole.contains(&(b, a)) {
                next.entry(a).or_default().push(b);
            }
        }
        let mut done: HashSet<usize> = HashSet::new();
        let mut starts: Vec<usize> = next.keys().copied().collect();
        starts.sort_unstable();
        for s in starts {
            if done.contains(&s) {
                continue;
            }
            let mut lp = vec![s];
            let mut cur = s;
            let mut closed = false;
            while let Some(nx) = next.get(&cur).filter(|v| v.len() == 1).map(|v| v[0]) {
                if nx == s {
                    closed = true;
                    break;
                }
                if lp.contains(&nx) {
                    break;
                }
                lp.push(nx);
                cur = nx;
            }
            done.extend(lp.iter().copied());
            if !closed || lp.len() < 3 {
                continue;
            }
            let mut c = [0.0_f32; 3];
            for v in &lp {
                c = add(c, mul(self.pos[*v], 1.0 / lp.len() as f32));
            }
            for k in 0..lp.len() {
                tris.push([self.pos[lp[(k + 1) % lp.len()]], self.pos[lp[k]], c]);
            }
        }
        Surf::Tris(tris)
    }
}

/// What the shape slides over.
enum Surf {
    /// The ideal sphere of a round mesh.
    Sphere { c: V3, r: f32 },
    /// Triangles (the mesh without the shape, holes closed).
    Tris(Vec<[V3; 3]>),
}

impl Surf {
    /// The nearest spot of the surface and its outward normal.
    fn closest(&self, p: V3) -> Option<(V3, V3)> {
        match self {
            Surf::Sphere { c, r } => {
                let d = sub(p, *c);
                let l = dot(d, d).sqrt();
                let u = if l > 1e-12 { mul(d, 1.0 / l) } else { [0.0, 0.0, 1.0] };
                Some((add(*c, mul(u, *r)), u))
            }
            Surf::Tris(tris) => {
                let mut best: Option<(f32, V3, V3)> = None;
                for [a, b, c] in tris {
                    let q = closest_on_triangle(p, *a, *b, *c);
                    let d = sub(p, q);
                    let d2 = dot(d, d);
                    if best.is_none_or(|x| d2 < x.0) {
                        best = Some((d2, q, unit(cross(sub(*b, *a), sub(*c, *a)))));
                    }
                }
                best.map(|x| (x.1, x.2))
            }
        }
    }
}

/// Least-squares sphere through `pts`: centre and radius.
fn solve_sphere(pts: &[[f64; 3]]) -> Option<([f64; 3], f64)> {
    if pts.len() < 8 {
        return None;
    }
    let mut mean = [0.0_f64; 3];
    for p in pts {
        for k in 0..3 {
            mean[k] += p[k] / pts.len() as f64;
        }
    }
    // |x|^2 = 2 c.x - k  ->  normal equations on (cx, cy, cz, k), x centred on the mean
    let mut m = [[0.0_f64; 5]; 4];
    for p in pts {
        let x = [p[0] - mean[0], p[1] - mean[1], p[2] - mean[2]];
        let row = [2.0 * x[0], 2.0 * x[1], 2.0 * x[2], -1.0];
        let y = x[0] * x[0] + x[1] * x[1] + x[2] * x[2];
        for i in 0..4 {
            for j in 0..4 {
                m[i][j] += row[i] * row[j];
            }
            m[i][4] += row[i] * y;
        }
    }
    for i in 0..4 {
        let piv = (i..4).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        if m[piv][i].abs() < 1e-12 {
            return None;
        }
        m.swap(i, piv);
        for r in 0..4 {
            if r != i {
                let f = m[r][i] / m[i][i];
                for c in i..5 {
                    m[r][c] -= f * m[i][c];
                }
            }
        }
    }
    let sol: Vec<f64> = (0..4).map(|i| m[i][4] / m[i][i]).collect();
    let r2 = sol[0] * sol[0] + sol[1] * sol[1] + sol[2] * sol[2] - sol[3];
    if !(r2 > 0.0) || !r2.is_finite() {
        return None;
    }
    Some(([sol[0] + mean[0], sol[1] + mean[1], sol[2] + mean[2]], r2.sqrt()))
}

/// The sphere a mesh is round enough to be, from the vertices of `faces`. Points off the sphere (the floor
/// of a recess, say) are thrown out and the fit repeated, so a dent does not pull it. It must then hold for
/// most vertices and for the faces' middles (a cube's corners fit a sphere, its faces do not) and not be
/// nearly flat. `None` = not a sphere.
fn fit_sphere(pos: &[V3], faces: &[&Vec<usize>], size: f32) -> Option<(V3, f32)> {
    let mut used: Vec<usize> = faces.iter().flat_map(|f| f.iter().copied()).collect();
    used.sort_unstable();
    used.dedup();
    let pt = |v: usize| [pos[v][0] as f64, pos[v][1] as f64, pos[v][2] as f64];
    let dist = |p: [f64; 3], c: [f64; 3]| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt();
    let all: Vec<[f64; 3]> = used.iter().map(|v| pt(*v)).collect();
    let (mut c, mut r) = solve_sphere(&all)?;
    let mut inlier = vec![true; pos.len()];
    // widest first, then tighter: points a little off the sphere (flat-inset rims) must not tilt the fit
    for tol in [0.06, 0.02, 0.004] {
        let keep: Vec<usize> = used.iter().copied().filter(|v| (dist(pt(*v), c) - r).abs() < tol * r).collect();
        if keep.len() < 8 {
            if tol > 0.05 {
                return None;
            }
            break;
        }
        let pts: Vec<[f64; 3]> = keep.iter().map(|v| pt(*v)).collect();
        let Some(fit) = solve_sphere(&pts) else { break };
        (c, r) = fit;
        inlier = vec![false; pos.len()];
        for v in &keep {
            inlier[*v] = true;
        }
    }
    if r > 20.0 * size as f64 {
        return None;
    }
    let near = used.iter().filter(|v| (dist(pt(**v), c) - r).abs() < 0.04 * r).count();
    if (near as f64) < 0.75 * used.len() as f64 {
        return None;
    }
    let (mut checked, mut ok_faces) = (0, 0);
    for f in faces {
        if !f.iter().all(|v| inlier[*v]) {
            continue;
        }
        checked += 1;
        let mut mid = [0.0_f64; 3];
        for v in f.iter() {
            let q = pt(*v);
            for k in 0..3 {
                mid[k] += q[k] / f.len() as f64;
            }
        }
        let d = dist(mid, c);
        if d > 0.88 * r && d < 1.03 * r {
            ok_faces += 1;
        }
    }
    if checked == 0 || (ok_faces as f64) < 0.9 * checked as f64 {
        return None;
    }
    Some(([c[0] as f32, c[1] as f32, c[2] as f32], r as f32))
}

/// The anchor (a spot of the surface with its normal) follows the mouse: its screen movement is turned into
/// a step in the tangent plane (solved from the screen projection, so it works under any camera) and
/// snapped back onto the surface; a few rounds converge, also around corners. A surface seen edge-on holds
/// the anchor still.
fn track_anchor(surf: &Surf, a0: V3, n0: V3, delta: [f32; 2], eps: f32, size: f32, project: &impl Fn(V3) -> Option<[f32; 2]>) -> Option<(V3, V3)> {
    let s_start = project(a0)?;
    let target = [s_start[0] + delta[0], s_start[1] + delta[1]];
    let (mut p, mut nrm) = (a0, n0);
    for _ in 0..8 {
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
        let Some((np, nn)) = surf.closest(q) else { break };
        p = np;
        nrm = nn;
    }
    Some((p, nrm))
}

/// The shortest turn that takes direction `a` to direction `b`.
struct Rot {
    axis: V3,
    sin: f32,
    cos: f32,
}

impl Rot {
    fn between(a: V3, b: V3) -> Rot {
        let (a, b) = (unit(a), unit(b));
        let x = cross(a, b);
        let s = dot(x, x).sqrt();
        let c = dot(a, b);
        if s > 1e-7 {
            return Rot { axis: mul(x, 1.0 / s), sin: s, cos: c };
        }
        if c > 0.0 {
            return Rot { axis: [0.0, 0.0, 1.0], sin: 0.0, cos: 1.0 };
        }
        let helper = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        Rot { axis: unit(cross(a, helper)), sin: 0.0, cos: -1.0 }
    }
    fn apply(&self, v: V3) -> V3 {
        let k = self.axis;
        add(add(mul(v, self.cos), mul(cross(k, v), self.sin)), mul(k, dot(k, v) * (1.0 - self.cos)))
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
    fn a_point_slides_over_a_curve_and_stays_on_the_sphere() {
        let m = quad_sphere(1.0, 2);
        let v = (0..m.pos.len()).max_by(|a, b| m.pos[*a][2].total_cmp(&m.pos[*b][2])).unwrap();
        for d in [[20.0, 0.0], [0.0, 35.0], [-45.0, -45.0], [70.0, 10.0]] {
            let (_, p) = m.surface_slide(&[v], d, top)[0];
            let l = dot(p, p).sqrt();
            assert!((l - 1.0).abs() < 1e-3, "left the sphere: {p:?} at {l}");
            assert!(p[2] > 0.0, "still on the upper side");
            assert!(d[0] == 0.0 || (p[0] - m.pos[v][0]) * d[0] > 0.0, "moved the way the mouse moved");
        }
    }

    /// The user's case: inset, extrude inward, inset again, then Surface Slide the inner shape.
    fn recessed_sphere() -> (EditMesh, Vec<usize>) {
        use crate::select::Selection;
        use std::collections::BTreeSet;
        let mut m = quad_sphere(1.0, 2);
        let f = (0..m.faces.len())
            .max_by(|a, b| {
                let z = |i: usize| m.faces[i].iter().map(|v| m.pos[*v][2]).sum::<f32>();
                z(*a).total_cmp(&z(*b))
            })
            .unwrap();
        let sel = Selection::from_faces(&m, &BTreeSet::from([f]));
        m.inset(&sel, 0.3).unwrap();
        let sel = Selection::from_faces(&m, &BTreeSet::from([f]));
        let new = m.extrude(&sel).unwrap();
        for v in new {
            let p = m.pos[v];
            m.pos[v] = mul(p, 0.85); // pushed inward
        }
        let sel = Selection::from_faces(&m, &BTreeSet::from([f]));
        m.inset(&sel, 0.3).unwrap();
        let sel = Selection::from_faces(&m, &BTreeSet::from([f]));
        let shape: Vec<usize> = (0..m.pos.len()).filter(|k| sel.verts[*k]).collect();
        (m, shape)
    }

    #[test]
    fn a_recessed_shape_slides_as_one_piece_and_keeps_its_depth() {
        let (m, shape) = recessed_sphere();
        let depth = |p: V3| dot(p, p).sqrt();
        for d in [[40.0, 0.0], [-30.0, 25.0], [0.0, -60.0]] {
            let r = m.surface_slide(&shape, d, top);
            assert_eq!(r.len(), shape.len());
            for (i, (a, pa)) in r.iter().enumerate() {
                assert!((depth(*pa) - depth(m.pos[*a])).abs() < 1e-4, "depth changed at {a}");
                for (b, pb) in &r[i + 1..] {
                    let (before, after) = (sub(m.pos[*a], m.pos[*b]), sub(*pa, *pb));
                    assert!((dot(before, before).sqrt() - dot(after, after).sqrt()).abs() < 1e-4, "shape was stretched");
                }
            }
            let moved = r.iter().map(|(v, p)| sub(*p, m.pos[*v])).fold([0.0; 3], add);
            assert!(moved[0] * d[0] + moved[1] * (-d[1]) > 0.0, "it went where the mouse went: {moved:?}");
        }
    }

    #[test]
    fn a_recessed_shape_does_not_collapse_onto_its_own_walls() {
        let (m, shape) = recessed_sphere();
        let r = m.surface_slide(&shape, [10.0, 0.0], top);
        let span = |pts: Vec<V3>| {
            let mut w = 0.0_f32;
            for a in &pts {
                for b in &pts {
                    let d = sub(*a, *b);
                    w = w.max(dot(d, d).sqrt());
                }
            }
            w
        };
        let before = span(shape.iter().map(|v| m.pos[*v]).collect());
        let after = span(r.iter().map(|(_, p)| *p).collect());
        assert!(before > 0.05 && (after - before).abs() < 1e-4, "{before} -> {after}");
    }

    #[test]
    fn a_dent_does_not_pull_the_sphere_fit() {
        let (m, shape) = recessed_sphere();
        let picked: std::collections::HashSet<usize> = shape.iter().copied().collect();
        let base: Vec<&Vec<usize>> = m.faces.iter().filter(|f| !f.iter().any(|v| picked.contains(v))).collect();
        let (c, r) = fit_sphere(&m.pos, &base, 2.0).expect("a dented sphere is still a sphere");
        assert!(dot(c, c).sqrt() < 1e-3 && (r - 1.0).abs() < 1e-3, "{c:?} {r}");
    }

    #[test]
    fn a_cube_is_not_a_sphere() {
        let m = cube();
        let faces: Vec<&Vec<usize>> = m.faces.iter().collect();
        assert!(fit_sphere(&m.pos, &faces, 2.0).is_none());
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
