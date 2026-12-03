//! Small 2D polygon helpers for drawing: triangulate a simple polygon (convex or concave, either winding)
//! and find a point that is really inside it. Pure maths, no UI.
//!
//! The editor tints selected faces and puts a dot in each face. A plain fan from the first vertex and the
//! average of the corners are only right for convex faces; an L-shaped face (after an inset, a dissolve or
//! a merge) needs these.

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Signed area: positive when the corners run counter-clockwise (y up).
pub fn signed_area(p: &[[f32; 2]]) -> f32 {
    let mut a = 0.0_f32;
    for i in 0..p.len() {
        let (p0, p1) = (p[i], p[(i + 1) % p.len()]);
        a += p0[0] * p1[1] - p1[0] * p0[1];
    }
    a * 0.5
}

/// True when no corner turns against the polygon's winding (collinear corners are fine).
pub fn is_convex(p: &[[f32; 2]]) -> bool {
    if p.len() < 4 {
        return true;
    }
    let s = signed_area(p).signum();
    (0..p.len()).all(|i| cross(p[i], p[(i + 1) % p.len()], p[(i + 2) % p.len()]) * s >= -1e-4)
}

/// Even-odd point test.
pub fn contains(p: &[[f32; 2]], q: [f32; 2]) -> bool {
    let mut inside = false;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
    }
    inside
}

/// Ear clipping. Returns triangles as indices into `p` (either winding; the triangles share the
/// polygon's winding). A simple polygon of n corners gives n - 2 triangles. Degenerate input (repeated
/// or collinear corners, self-crossing) never panics: stuck rings are fanned, so something is returned.
pub fn triangulate(p: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = p.len();
    if n < 3 || p.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
        return vec![];
    }
    let s = if signed_area(p) < 0.0 { -1.0 } else { 1.0 };
    let mut ring: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while ring.len() > 3 {
        let m = ring.len();
        let mut clipped = false;
        for k in 0..m {
            let (i0, i1, i2) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
            let (a, b, c) = (p[i0], p[i1], p[i2]);
            if cross(a, b, c) * s <= 1e-9 {
                continue; // reflex or flat corner: not an ear
            }
            let blocked = ring.iter().any(|&j| {
                if j == i0 || j == i1 || j == i2 {
                    return false;
                }
                let q = p[j];
                if q == a || q == b || q == c {
                    return false;
                }
                cross(a, b, q) * s >= 0.0 && cross(b, c, q) * s >= 0.0 && cross(c, a, q) * s >= 0.0
            });
            if !blocked {
                out.push([i0, i1, i2]);
                ring.remove(k);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Stuck (degenerate): drop a flat corner if there is one, else fan what is left.
            if let Some(k) = (0..m).find(|&k| cross(p[ring[(k + m - 1) % m]], p[ring[k]], p[ring[(k + 1) % m]]).abs() <= 1e-9) {
                ring.remove(k);
            } else {
                for k in 1..m - 1 {
                    out.push([ring[0], ring[k], ring[k + 1]]);
                }
                return out;
            }
        }
    }
    if ring.len() == 3 && cross(p[ring[0]], p[ring[1]], p[ring[2]]).abs() > 1e-9 {
        out.push([ring[0], ring[1], ring[2]]);
    }
    out
}

/// A point inside the polygon: the area centroid when it lies inside (always for convex shapes), else the
/// centre of the largest triangle of the triangulation (an L or U shape's centroid can be outside).
pub fn interior_point(p: &[[f32; 2]]) -> Option<[f32; 2]> {
    if p.len() < 3 {
        return None;
    }
    let a = signed_area(p);
    if a.abs() > 1e-9 {
        let (mut cx, mut cy) = (0.0_f32, 0.0_f32);
        for i in 0..p.len() {
            let (p0, p1) = (p[i], p[(i + 1) % p.len()]);
            let w = p0[0] * p1[1] - p1[0] * p0[1];
            cx += (p0[0] + p1[0]) * w;
            cy += (p0[1] + p1[1]) * w;
        }
        let c = [cx / (6.0 * a), cy / (6.0 * a)];
        if c[0].is_finite() && c[1].is_finite() && contains(p, c) {
            return Some(c);
        }
    }
    let t = triangulate(p).into_iter().max_by(|x, y| {
        let ar = |t: &[usize; 3]| cross(p[t[0]], p[t[1]], p[t[2]]).abs();
        ar(x).total_cmp(&ar(y))
    })?;
    Some([(p[t[0]][0] + p[t[1]][0] + p[t[2]][0]) / 3.0, (p[t[0]][1] + p[t[1]][1] + p[t[2]][1]) / 3.0])
}

/// A point inside a (nearly planar) 3D polygon that does NOT depend on the camera: the area centroid in the
/// polygon's own plane, or the middle of its largest triangle when that centroid falls outside (L / U shapes).
/// Drawing a face dot here keeps it stuck to the face while the view orbits; the centroid of the projected
/// outline moves around inside the face under perspective.
pub fn interior_point_3d(p: &[[f32; 3]]) -> Option<[f32; 3]> {
    if p.len() < 3 {
        return None;
    }
    let n = p.len() as f32;
    let cen = p.iter().fold([0.0_f32; 3], |a, q| [a[0] + q[0] / n, a[1] + q[1] / n, a[2] + q[2] / n]);
    // Newell normal of the outline.
    let mut nv = [0.0_f32; 3];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        nv[0] += (a[1] - b[1]) * (a[2] + b[2]);
        nv[1] += (a[2] - b[2]) * (a[0] + b[0]);
        nv[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let len = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
    if !(len.is_finite() && len > 1e-12) {
        return Some(cen);
    }
    let nv = [nv[0] / len, nv[1] / len, nv[2] / len];
    let helper = if nv[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let cr = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let u = cr(nv, helper);
    let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let u = [u[0] / ul, u[1] / ul, u[2] / ul];
    let v = cr(nv, u);
    let dotp = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let flat: Vec<[f32; 2]> = p.iter().map(|q| {
        let d = [q[0] - cen[0], q[1] - cen[1], q[2] - cen[2]];
        [dotp(d, u), dotp(d, v)]
    }).collect();
    let c = interior_point(&flat)?;
    Some([cen[0] + u[0] * c[0] + v[0] * c[1], cen[1] + u[1] * c[0] + v[1] * c[1], cen[2] + u[2] * c[0] + v[2] * c[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l_shape() -> Vec<[f32; 2]> {
        vec![[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 4.0], [0.0, 4.0]]
    }
    fn tri_area(p: &[[f32; 2]], t: [usize; 3]) -> f32 {
        cross(p[t[0]], p[t[1]], p[t[2]]).abs() * 0.5
    }

    #[test]
    fn l_shape_is_concave_and_triangulates_to_its_own_area() {
        let p = l_shape();
        assert!(!is_convex(&p));
        let t = triangulate(&p);
        assert_eq!(t.len(), 4);
        let sum: f32 = t.iter().map(|&t| tri_area(&p, t)).sum();
        assert!((sum - 7.0).abs() < 1e-4, "{sum}");
        // No triangle may reach into the notch (the missing corner square 1..4 x 1..4).
        for t in &t {
            let c = [(p[t[0]][0] + p[t[1]][0] + p[t[2]][0]) / 3.0, (p[t[0]][1] + p[t[1]][1] + p[t[2]][1]) / 3.0];
            assert!(contains(&p, c), "triangle centre {c:?} is outside the L");
        }
    }

    #[test]
    fn either_winding_works() {
        let mut p = l_shape();
        p.reverse();
        let t = triangulate(&p);
        let sum: f32 = t.iter().map(|&t| tri_area(&p, t)).sum();
        assert_eq!(t.len(), 4);
        assert!((sum - 7.0).abs() < 1e-4);
    }

    #[test]
    fn convex_quad_is_two_triangles() {
        let q = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        assert!(is_convex(&q));
        assert_eq!(triangulate(&q).len(), 2);
    }

    #[test]
    fn centroid_outside_an_l_is_replaced_by_an_inside_point() {
        // A thin U: the plain centroid lies in the gap.
        let u = vec![[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [4.0, 5.0], [4.0, 1.0], [1.0, 1.0], [1.0, 5.0], [0.0, 5.0]];
        let c = interior_point(&u).unwrap();
        assert!(contains(&u, c), "{c:?}");
        let q = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        assert_eq!(interior_point(&q), Some([1.0, 1.0]));
    }

    #[test]
    fn degenerate_input_does_not_panic() {
        assert!(triangulate(&[]).is_empty());
        assert!(triangulate(&[[0.0, 0.0], [1.0, 1.0]]).is_empty());
        let _ = triangulate(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]]);
        let _ = triangulate(&[[0.0, 0.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [1.0, 1.0]]);
        let _ = triangulate(&[[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]); // bow tie
        let _ = interior_point(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]);
        assert!(triangulate(&[[f32::NAN, 0.0], [1.0, 0.0], [1.0, 1.0]]).is_empty());
    }

    #[test]
    fn interior_point_3d_is_the_plane_centroid_and_ignores_the_view() {
        // A tilted square: the centroid is its middle.
        let sq = [[0.0, 0.0, 0.0], [2.0, 0.0, 1.0], [2.0, 2.0, 1.0], [0.0, 2.0, 0.0]];
        let c = interior_point_3d(&sq).unwrap();
        assert!((c[0] - 1.0).abs() < 1e-4 && (c[1] - 1.0).abs() < 1e-4 && (c[2] - 0.5).abs() < 1e-4, "{c:?}");
        // A trapezoid: the centroid sits nearer the long side, not at the vertex mean.
        let tz = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [3.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let c = interior_point_3d(&tz).unwrap();
        assert!((c[0] - 2.0).abs() < 1e-4 && c[1] < 0.5, "{c:?}");
    }

    #[test]
    fn interior_point_3d_of_an_l_shape_lies_inside_it() {
        let l: Vec<[f32; 3]> = l_shape().iter().map(|q| [q[0], 0.0, q[1]]).collect();
        let c = interior_point_3d(&l).unwrap();
        assert!(contains(&l_shape(), [c[0], c[2]]), "{c:?}");
        assert!(c[1].abs() < 1e-4);
    }
}
