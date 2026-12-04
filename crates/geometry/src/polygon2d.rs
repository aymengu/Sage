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

/// The spot for a face's dot, as a point in 3D: the average of the corners when it lies inside the face,
/// else a point inside it. It is worked out in the face's own plane, so it does not depend on the view:
/// the dot stays glued to the face while the camera orbits (an outline on SCREEN gives a centre that drifts).
pub fn interior_point_3d(p: &[[f32; 3]]) -> Option<[f32; 3]> {
    if p.len() < 3 || p.iter().any(|q| q.iter().any(|v| !v.is_finite())) {
        return None;
    }
    let inv = 1.0 / p.len() as f32;
    let mut o = [0.0_f32; 3];
    for q in p {
        for i in 0..3 {
            o[i] += q[i] * inv;
        }
    }
    // Newell normal.
    let mut n = [0.0_f32; 3];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !(l > 1e-12) {
        return Some(o); // a degenerate face: the average is all there is
    }
    let n = [n[0] / l, n[1] / l, n[2] / l];
    let h = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let cr = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let u = cr(n, h);
    let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let u = [u[0] / ul, u[1] / ul, u[2] / ul];
    let v = cr(n, u);
    let d = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let q: Vec<[f32; 2]> = p.iter().map(|x| { let r = [x[0] - o[0], x[1] - o[1], x[2] - o[2]]; [d(r, u), d(r, v)] }).collect();
    if contains(&q, [0.0, 0.0]) {
        return Some(o);
    }
    let c = interior_point(&q)?;
    Some([o[0] + u[0] * c[0] + v[0] * c[1], o[1] + u[1] * c[0] + v[1] * c[1], o[2] + u[2] * c[0] + v[2] * c[1]])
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

    fn tilt(p: [f32; 2], x: f32) -> [f32; 3] {
        // Lift the 2D shape into 3D, rotated about the x axis by `x` radians and moved.
        [p[0] + 5.0, p[1] * x.cos() - 2.0, p[1] * x.sin() + 7.0]
    }

    #[test]
    fn the_3d_dot_is_the_corner_average_for_a_convex_face_and_ignores_the_view() {
        let sq = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let q: Vec<[f32; 3]> = sq.iter().map(|p| tilt(*p, 0.7)).collect();
        let d = interior_point_3d(&q).unwrap();
        let avg = tilt([1.0, 1.0], 0.7);
        for i in 0..3 {
            assert!((d[i] - avg[i]).abs() < 1e-4, "{d:?} vs {avg:?}");
        }
    }

    #[test]
    fn the_3d_dot_of_an_l_shaped_face_lies_inside_it() {
        for x in [0.0_f32, 0.9, 2.1] {
            let q: Vec<[f32; 3]> = l_shape().iter().map(|p| tilt(*p, x)).collect();
            let d = interior_point_3d(&q).unwrap();
            // Bring the dot back into the face's own 2D frame and test it there.
            let back = [d[0] - 5.0, (d[1] + 2.0) * x.cos() + (d[2] - 7.0) * x.sin()];
            assert!(contains(&l_shape(), back), "x = {x}: {back:?} is outside the L");
        }
        assert!(interior_point_3d(&[[0.0; 3], [1.0, 0.0, 0.0]]).is_none());
        assert!(interior_point_3d(&[[f32::NAN; 3]; 3]).is_none());
    }
}

/// Does the segment `a`-`b` touch the rectangle `lo`..`hi` (corners in any case already ordered)?
/// An end inside counts; otherwise the segment must cross the rectangle (Liang-Barsky clipping).
pub fn segment_hits_rect(a: [f32; 2], b: [f32; 2], lo: [f32; 2], hi: [f32; 2]) -> bool {
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    let d = [b[0] - a[0], b[1] - a[1]];
    for (p, q) in [(-d[0], a[0] - lo[0]), (d[0], hi[0] - a[0]), (-d[1], a[1] - lo[1]), (d[1], hi[1] - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Does the polygon overlap the rectangle `lo`..`hi` at all: a corner inside, an edge crossing it, or
/// the rectangle lying wholly inside the polygon.
pub fn polygon_hits_rect(p: &[[f32; 2]], lo: [f32; 2], hi: [f32; 2]) -> bool {
    if p.len() < 3 {
        return false;
    }
    (0..p.len()).any(|k| segment_hits_rect(p[k], p[(k + 1) % p.len()], lo, hi)) || contains(p, lo)
}
