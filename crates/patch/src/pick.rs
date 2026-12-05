//! Screen pick for multires sculpting: a ray against the cage's bicubic limit patches, answering
//! **which patch and where in it** (`patch id`, `uv`), the pair `DispStore::stamp` takes.
//!
//! No GPU is involved, so it runs (and is tested) headless. Per patch the ray is first tested
//! against the box around the 16 control points (a Bezier patch stays inside its control hull),
//! then against a coarse grid of the patch's own surface; each grid triangle the ray crosses seeds
//! a Newton solve of `P(u, v) = origin + t * dir` on the exact patch, and the nearest solution
//! wins. The surface tested is the **base limit surface**: height tiles do not move the pick yet.
//!
//! Everything is in the cage's space: the caller brings the mouse ray into the object's space.

use glam::{DMat3, DVec3, Vec3};

use crate::limit::PatchCtrl;

/// Grid cells per patch side for the coarse test (two triangles per cell).
const GRID: usize = 8;
/// Newton steps for one seed.
const NEWTON_STEPS: usize = 12;
/// How far outside [0, 1] a hit may land and still count (it is clamped back onto the patch).
const UV_SLACK: f64 = 1e-6;

/// Where a ray met the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatchHit {
    /// Index into the patch slice (the cage quad index, also the `DispStore` patch id).
    pub patch: u32,
    /// Position in the patch's uv square, both in `[0, 1]`.
    pub uv: [f32; 2],
    /// Ray parameter: the hit is `origin + t * dir`.
    pub t: f32,
    /// The surface point.
    pub point: Vec3,
    /// Unit surface normal `dP/du x dP/dv` (its sign follows the patch's own uv orientation, so it
    /// may point into the shape; compare with the ray to tell front from back). Zero where the
    /// patch is degenerate.
    pub normal: Vec3,
}

fn bern(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t]
}

/// Derivative of [`bern`].
fn dbern(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [-3.0 * s * s, 3.0 * s * s - 6.0 * t * s, 6.0 * t * s - 3.0 * t * t, 3.0 * t * t]
}

/// The patch point and its two partial derivatives at `(u, v)`, in double precision.
pub fn eval_derivs(c: &PatchCtrl, u: f64, v: f64) -> (DVec3, DVec3, DVec3) {
    let (bu, bv, du, dv) = (bern(u), bern(v), dbern(u), dbern(v));
    let (mut p, mut pu, mut pv) = (DVec3::ZERO, DVec3::ZERO, DVec3::ZERO);
    for a in 0..4 {
        for b in 0..4 {
            let q = c[a * 4 + b].as_dvec3();
            p += bu[a] * bv[b] * q;
            pu += du[a] * bv[b] * q;
            pv += bu[a] * dv[b] * q;
        }
    }
    (p, pu, pv)
}

/// Range of `t` over which the ray is inside the box `[lo, hi]`, or `None`.
fn slab(o: DVec3, d: DVec3, lo: DVec3, hi: DVec3) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-30 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return None;
            }
        } else {
            let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((t0, t1))
}

/// Moeller-Trumbore: `(t, b1, b2)` of the ray against triangle `a b c`, or `None`.
fn tri(o: DVec3, d: DVec3, a: DVec3, b: DVec3, c: DVec3) -> Option<(f64, f64, f64)> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-300 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let b1 = s.dot(p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&b1) {
        return None;
    }
    let q = s.cross(e1);
    let b2 = d.dot(q) * inv;
    if b2 < -1e-9 || b1 + b2 > 1.0 + 1e-9 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0).then_some((t, b1, b2))
}

/// Newton solve of `P(u, v) = o + t d` from a seed. Returns `(u, v, t)` on the patch.
fn refine(c: &PatchCtrl, o: DVec3, d: DVec3, seed: (f64, f64, f64), tol: f64) -> Option<(f64, f64, f64)> {
    let (mut u, mut v, mut t) = seed;
    for _ in 0..NEWTON_STEPS {
        let (p, pu, pv) = eval_derivs(c, u, v);
        let f = p - o - t * d;
        if f.length() < tol {
            break;
        }
        let j = DMat3::from_cols(pu, pv, -d);
        if j.determinant().abs() < 1e-300 {
            return None;
        }
        let dx = j.inverse() * (-f);
        u = (u + dx.x).clamp(0.0, 1.0);
        v = (v + dx.y).clamp(0.0, 1.0);
        t += dx.z;
    }
    // Judge the clamped point: a ray that passes beside the patch leaves a residual here.
    let (p, _, _) = eval_derivs(c, u, v);
    let on_ray = (p - o).dot(d) / d.length_squared();
    let miss = (p - (o + on_ray * d)).length();
    (miss < tol * 4.0 && on_ray >= 0.0 && u > -UV_SLACK && v > -UV_SLACK).then_some((u, v, on_ray))
}

/// The nearest hit of the ray `origin + t * dir` (`t >= 0`) on `patches`, or `None`. `dir` need not
/// be a unit vector, but must not be zero.
pub fn pick_ray(patches: &[PatchCtrl], origin: Vec3, dir: Vec3) -> Option<PatchHit> {
    let (o, d) = (origin.as_dvec3(), dir.as_dvec3());
    if d.length_squared() == 0.0 || !d.is_finite() || !o.is_finite() {
        return None;
    }
    let mut best: Option<(f64, usize, f64, f64)> = None;
    for (pi, c) in patches.iter().enumerate() {
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for q in c {
            lo = lo.min(q.as_dvec3());
            hi = hi.max(q.as_dvec3());
        }
        let pad = 1e-9 * (hi - lo).length().max(1.0);
        let Some((t0, _)) = slab(o, d, lo - DVec3::splat(pad), hi + DVec3::splat(pad)) else { continue };
        if best.is_some_and(|b| t0 > b.0) {
            continue;
        }
        // Length scale for tolerances: the patch's own size.
        let tol = 1e-7 * (hi - lo).length().max(1e-6);
        // How far (in `t`) a coarse hit may be behind the best exact one and still hold the truth.
        let slop = 0.5 * (hi - lo).length() / d.length();

        let w = GRID + 1;
        let mut pts = Vec::with_capacity(w * w);
        for i in 0..w {
            for j in 0..w {
                pts.push(eval_derivs(c, i as f64 / GRID as f64, j as f64 / GRID as f64).0);
            }
        }
        for i in 0..GRID {
            for j in 0..GRID {
                let (p00, p10, p01, p11) = (pts[i * w + j], pts[(i + 1) * w + j], pts[i * w + j + 1], pts[(i + 1) * w + j + 1]);
                let (u0, v0, s) = (i as f64 / GRID as f64, j as f64 / GRID as f64, 1.0 / GRID as f64);
                // Both triangles of the cell; the seed is the hit's barycentric position in uv.
                let hits = [
                    tri(o, d, p00, p10, p11).map(|(t, b1, b2)| (t, u0 + s * (b1 + b2), v0 + s * b2)),
                    tri(o, d, p00, p11, p01).map(|(t, b1, b2)| (t, u0 + s * b1, v0 + s * (b1 + b2))),
                ];
                for (t, u, v) in hits.into_iter().flatten() {
                    // The grid is only a seed: skip it when it is far behind the best exact hit.
                    if best.is_some_and(|b| t > b.0 + slop) {
                        continue;
                    }
                    if let Some((ru, rv, rt)) = refine(c, o, d, (u, v, t), tol) {
                        if best.is_none_or(|b| rt < b.0) {
                            best = Some((rt, pi, ru, rv));
                        }
                    }
                }
            }
        }
        // A ray that only grazes the surface can slip between the chords of the grid while the
        // curve itself is touched: also start Newton from every grid point near the ray.
        let reach = 1.5 * (hi - lo).length() / GRID as f64;
        for i in 0..w {
            for j in 0..w {
                let p = pts[i * w + j];
                let t = (p - o).dot(d) / d.length_squared();
                if t < 0.0 || (p - (o + t * d)).length() > reach {
                    continue;
                }
                if let Some((ru, rv, rt)) = refine(c, o, d, (i as f64 / GRID as f64, j as f64 / GRID as f64, t), tol) {
                    if best.is_none_or(|b| rt < b.0) {
                        best = Some((rt, pi, ru, rv));
                    }
                }
            }
        }
    }
    let (t, pi, u, v) = best?;
    let (p, pu, pv) = eval_derivs(&patches[pi], u, v);
    let n = pu.cross(pv);
    Some(PatchHit {
        patch: pi as u32,
        uv: [u as f32, v as f32],
        t: t as f32,
        point: p.as_vec3(),
        normal: if n.length_squared() > 0.0 { n.normalize().as_vec3() } else { Vec3::ZERO },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cage::Cage, limit};
    use forge_geometry::Mesh;

    /// A bicubic patch over `[0, w] x [0, h]` in x, y whose height is `z(x, y)` sampled on the
    /// control grid (not exact, but a smooth known surface to compare against `eval_derivs`).
    fn dome() -> PatchCtrl {
        let mut c = [Vec3::ZERO; 16];
        for a in 0..4 {
            for b in 0..4 {
                let (x, y) = (a as f32 / 3.0, b as f32 / 3.0);
                let z = if (1..3).contains(&a) && (1..3).contains(&b) { 0.8 } else { 0.0 };
                c[a * 4 + b] = Vec3::new(x, y, z);
            }
        }
        c
    }

    fn flat() -> PatchCtrl {
        let mut c = dome();
        for p in &mut c {
            p.z = 0.0;
        }
        c
    }

    fn cube_patches() -> Vec<PatchCtrl> {
        let cage = Cage::from_mesh(&Mesh::cube(1.0)).unwrap();
        limit::build(&cage).unwrap()
    }

    #[test]
    fn flat_patch_returns_the_uv_under_the_ray() {
        let h = pick_ray(&[flat()], Vec3::new(0.3, 0.7, 2.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
        assert_eq!(h.patch, 0);
        assert!((h.uv[0] - 0.3).abs() < 1e-5 && (h.uv[1] - 0.7).abs() < 1e-5, "{h:?}");
        assert!((h.t - 2.0).abs() < 1e-5);
        assert!(h.point.distance(Vec3::new(0.3, 0.7, 0.0)) < 1e-5);
        assert!((h.normal.z.abs() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_ray_beside_the_patch_misses() {
        let p = [flat()];
        assert!(pick_ray(&p, Vec3::new(1.5, 0.5, 2.0), Vec3::NEG_Z).is_none());
        assert!(pick_ray(&p, Vec3::new(0.5, -0.2, 2.0), Vec3::NEG_Z).is_none());
        // Pointing away, and a ray parallel to the patch above it, also miss.
        assert!(pick_ray(&p, Vec3::new(0.5, 0.5, 2.0), Vec3::Z).is_none());
        assert!(pick_ray(&p, Vec3::new(0.5, 0.5, 2.0), Vec3::X).is_none());
        // Nothing to hit, and a zero or NaN direction.
        assert!(pick_ray(&[], Vec3::ZERO, Vec3::X).is_none());
        assert!(pick_ray(&p, Vec3::new(0.5, 0.5, 2.0), Vec3::ZERO).is_none());
        assert!(pick_ray(&p, Vec3::new(0.5, 0.5, 2.0), Vec3::new(f32::NAN, 0.0, -1.0)).is_none());
    }

    #[test]
    fn a_curved_patch_is_hit_on_the_curve_not_on_its_chords() {
        let c = dome();
        // Many rays straight down: the hit must lie on the ray, on the exact patch, at the uv the
        // patch maps to that (x, y) (x and y are linear in u and v for this patch).
        for i in 0..21 {
            for j in 0..21 {
                let (x, y) = (0.02 + i as f32 * 0.048, 0.02 + j as f32 * 0.048);
                let h = pick_ray(&[c], Vec3::new(x, y, 5.0), Vec3::NEG_Z).unwrap();
                assert!((h.uv[0] - x).abs() < 1e-4 && (h.uv[1] - y).abs() < 1e-4, "({x}, {y}) -> {h:?}");
                let on_patch = limit::eval(&c, h.uv[0], h.uv[1]);
                assert!(on_patch.distance(h.point) < 1e-4);
                assert!(Vec3::new(x, y, h.point.z).distance(h.point) < 1e-4, "hit is on the ray");
                assert!((5.0 - h.t - h.point.z).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn the_nearest_of_two_patches_wins() {
        let mut high = flat();
        for p in &mut high {
            p.z = 1.0;
        }
        // Same footprint, one above the other: from above the high one is hit, from below the flat one.
        let both = [flat(), high];
        let from_above = pick_ray(&both, Vec3::new(0.5, 0.5, 3.0), Vec3::NEG_Z).unwrap();
        assert_eq!(from_above.patch, 1);
        assert!((from_above.t - 2.0).abs() < 1e-5);
        let from_below = pick_ray(&both, Vec3::new(0.5, 0.5, -3.0), Vec3::Z).unwrap();
        assert_eq!(from_below.patch, 0);
        assert!((from_below.t - 3.0).abs() < 1e-5);
    }

    #[test]
    fn a_ray_along_a_shared_edge_still_hits() {
        // Two patches side by side meeting at x = 1: a ray exactly over the seam.
        let left = flat();
        let mut right = flat();
        for p in &mut right {
            p.x += 1.0;
        }
        let h = pick_ray(&[left, right], Vec3::new(1.0, 0.5, 2.0), Vec3::NEG_Z).expect("the seam is not a hole");
        assert!(h.point.distance(Vec3::new(1.0, 0.5, 0.0)) < 1e-4);
        assert!(h.patch < 2);
    }

    #[test]
    fn rays_at_a_cube_cage_hit_its_limit_surface() {
        let patches = cube_patches();
        assert_eq!(patches.len(), 6);
        // From each axis towards the middle: a hit on the surface, in front of the middle, and the
        // seven directions give patches that are not all the same one.
        let mut seen = std::collections::BTreeSet::new();
        for dir in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
            let h = pick_ray(&patches, dir * 5.0, -dir).expect("a ray at the middle of a closed shape hits");
            assert!(h.t > 3.5 && h.t < 5.0, "entry point is near the surface: {h:?}");
            // The limit surface of a unit cube is a rounded cube; the hit is on the right side of it.
            assert!(h.point.dot(dir) > 0.3, "{h:?}");
            assert!(limit::eval(&patches[h.patch as usize], h.uv[0], h.uv[1]).distance(h.point) < 1e-4);
            // Front face: the ray runs against the outside normal, whichever way the patch's uv turns.
            assert!(h.normal.dot(dir).abs() > 0.9, "{h:?}");
            seen.insert(h.patch);
        }
        assert_eq!(seen.len(), 6, "each axis direction lands on its own patch");
    }

    #[test]
    fn a_ray_through_a_known_surface_point_hits_at_or_before_it() {
        let patches = cube_patches();
        // Deterministic pseudo-random surface points and view directions: the ray passes through
        // the point, so there is a hit, and the nearest one is no farther than the point itself.
        let mut s = 0x2545F4914F6CDD1Du64;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f32 / (1u64 << 53) as f32
        };
        for n in 0..300 {
            let pi = (rnd() * 6.0) as usize % 6;
            let (u, v) = (rnd(), rnd());
            let target = limit::eval(&patches[pi], u, v);
            let d = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5).normalize();
            let o = target - d * (2.0 + 3.0 * rnd());
            let known = (target - o).length();
            let h = pick_ray(&patches, o, d).unwrap_or_else(|| panic!("ray {n} through patch {pi} ({u}, {v}) missed"));
            assert!(h.t <= known + 1e-3, "ray {n}: hit at {} but the surface is already at {known}", h.t);
            assert!(limit::eval(&patches[h.patch as usize], h.uv[0], h.uv[1]).distance(h.point) < 1e-4);
            assert!((o + d * h.t).distance(h.point) < 1e-4, "ray {n}: hit is on the ray");
        }
    }

    #[test]
    fn a_ray_that_passes_wide_of_the_shape_misses() {
        let patches = cube_patches();
        for k in 0..20 {
            let a = k as f32 * 0.31;
            // The unit cube's limit surface stays within about 0.9 of the origin; aim 3 away.
            let o = Vec3::new(3.0 * a.cos(), 3.0 * a.sin(), 4.0);
            assert!(pick_ray(&patches, o, Vec3::NEG_Z).is_none(), "ray {k}");
        }
    }

    #[test]
    fn the_default_sphere_is_picked_on_its_radius_and_stays_cheap() {
        let sphere = forge_geometry::quad_sphere(1.0, 2).to_mesh(None).unwrap();
        let cage = Cage::from_mesh(&sphere).unwrap();
        let patches = limit::build(&cage).unwrap();
        assert_eq!(patches.len(), 96);
        let start = std::time::Instant::now();
        let mut hits = 0;
        for k in 0..400 {
            // Rays from a ring of eyes towards points spread over the middle of the sphere.
            let a = k as f32 * 0.7;
            let eye = Vec3::new(4.0 * a.cos(), 4.0 * a.sin() * 0.6, 2.0 + (k % 7) as f32 * 0.4);
            let aim = Vec3::new(((k * 37) % 100) as f32 / 100.0 - 0.5, ((k * 59) % 100) as f32 / 100.0 - 0.5, ((k * 83) % 100) as f32 / 100.0 - 0.5) * 1.2;
            let d = (aim - eye).normalize();
            let off = (aim - eye).cross(d).length(); // zero: the ray passes through `aim`
            assert!(off < 1e-3);
            if let Some(h) = pick_ray(&patches, eye, d) {
                // The limit surface shrinks a little inside the unit-sphere cage (about 0.95).
                let r = h.point.length();
                assert!((0.9..1.0).contains(&r), "hit at radius {r}");
                assert!(limit::eval(&patches[h.patch as usize], h.uv[0], h.uv[1]).distance(h.point) < 1e-4);
                hits += 1;
            } else {
                // Only a ray that passes clear of the ball (radius about 0.95) may miss the surface.
                let t = -eye.dot(d);
                assert!((eye + d * t).length() > 0.9, "ray {k} should have hit");
            }
        }
        assert!(hits > 100, "{hits}");
        // Debug build, 400 picks over 96 patches: generous bound that still catches an accidental
        // quadratic blow-up.
        assert!(start.elapsed().as_secs_f32() < 5.0, "{:?}", start.elapsed());
    }
}
