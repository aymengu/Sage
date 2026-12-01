//! The Catmull-Clark **limit surface** of a quad cage as one bicubic Bezier patch per quad.
//!
//! The old shader surface blended the cage vertices' tangent planes, so it passed *through* the
//! cage vertices and bulged around a cube. Catmull-Clark approximates its cage and shrinks
//! towards the middle of it (a cube becomes roughly a sphere), which is what Blender shows.
//!
//! How the patches are made:
//!
//! 1. The cage is refined `K` Catmull-Clark steps; the exact limit position of every refined
//!    vertex is known in closed form (the n²v + 4Σe + Σd mask).
//! 2. Each cage quad owns a `(2^K + 1)²` grid of those limit points, indexed by the quad's own
//!    (u, v).
//! 3. A bicubic Bezier is fitted to the grid. The 4 corners are the exact limit points. The 8
//!    edge points come from a 1-D least-squares fit of the shared edge's samples, done once per
//!    edge in a canonical direction, so both neighbours get bit-identical boundary curves
//!    (crack-free). The 4 interior points are the least-squares fit of the grid.
//!
//! A quad whose limit patch is bicubic (all corners regular, away from boundaries) is
//! reproduced exactly, since a cubic is recovered exactly by the fit. Quads touching an
//! extraordinary vertex get a close fit (a bicubic cannot match the singular parametrisation
//! there). Cages too large for the refinement budget get no patches ([`build`] returns `None`)
//! and the renderer keeps the old evaluator for them.

use std::collections::HashMap;

use glam::{DVec3, Vec3};

use crate::cage::{subdivide_creased, Cage};

/// Refined quads allowed in total (the work and memory of the refinement).
pub const REFINED_QUAD_BUDGET: usize = 1_200_000;
/// Deepest refinement. Four steps give 17 x 17 samples per quad.
pub const MAX_LEVELS: u32 = 4;
/// Fewest refinement steps that still over-determine the 16 control points (5 x 5 samples).
pub const MIN_LEVELS: u32 = 2;

/// 16 control points per patch: index `a * 4 + b`, `a` along u, `b` along v. u runs from the
/// quad's vertex 0 to vertex 1 and v from vertex 0 to vertex 3, like the shader's `uv`.
pub type PatchCtrl = [Vec3; 16];

/// Refinement steps used for a cage of `quads` patches, or `None` when it is too big.
pub fn levels_for(quads: usize) -> Option<u32> {
    (MIN_LEVELS..=MAX_LEVELS).rev().find(|&k| quads.saturating_mul(4usize.pow(k)) <= REFINED_QUAD_BUDGET)
}

/// Exact limit positions of every vertex of a quad mesh (Catmull-Clark masks): interior
/// vertices of valence n >= 3 use (n²v + 4Σe + Σd) / (n(n+5)); a vertex on exactly two
/// boundary edges uses the cubic B-spline limit (4v + a + b) / 6; anything else stays put.
pub fn limit_positions(pos: &[Vec3], quads: &[[u32; 4]]) -> Vec<Vec3> {
    limit_positions_creased(pos, quads, &HashMap::new())
}

/// [`limit_positions`] with creases that are sharp for good (every `sharpness > 0` entry is
/// treated as infinitely sharp; [`settled_limit`] first refines away the finite part). A vertex
/// on exactly two sharp edges is a crease vertex with the cubic B-spline limit
/// `(4v + a + b) / 6`, on three or more a corner that stays put, on one a dart that keeps the
/// smooth mask (a close approximation, not exact).
pub fn limit_positions_creased(pos: &[Vec3], quads: &[[u32; 4]], creases: &HashMap<(u32, u32), f32>) -> Vec<Vec3> {
    let n = pos.len();
    let mut edge_faces: HashMap<(u32, u32), u32> = HashMap::with_capacity(quads.len() * 2);
    for q in quads {
        for j in 0..4 {
            let (a, b) = (q[j], q[(j + 1) % 4]);
            *edge_faces.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let mut nbrs: Vec<Vec<u32>> = vec![vec![]; n];
    let mut boundary: Vec<Vec<u32>> = vec![vec![]; n];
    for (&(a, b), &c) in &edge_faces {
        nbrs[a as usize].push(b);
        nbrs[b as usize].push(a);
        if c == 1 {
            boundary[a as usize].push(b);
            boundary[b as usize].push(a);
        }
    }
    let mut diag_sum = vec![DVec3::ZERO; n];
    let mut faces = vec![0u32; n];
    for q in quads {
        for k in 0..4 {
            let v = q[k] as usize;
            diag_sum[v] += pos[q[(k + 2) % 4] as usize].as_dvec3();
            faces[v] += 1;
        }
    }
    (0..n)
        .map(|v| {
            let p = pos[v].as_dvec3();
            let valence = nbrs[v].len();
            let manifold_interior = valence >= 3
                && boundary[v].is_empty()
                && faces[v] as usize == valence
                && nbrs[v].iter().all(|&o| edge_faces[&(o.min(v as u32), o.max(v as u32))] == 2);
            let sharp: Vec<u32> = if manifold_interior && !creases.is_empty() {
                nbrs[v]
                    .iter()
                    .copied()
                    .filter(|&o| creases.get(&(o.min(v as u32), o.max(v as u32))).is_some_and(|&s| s > 0.0))
                    .collect()
            } else {
                vec![]
            };
            let out = if sharp.len() == 2 {
                (4.0 * p + pos[sharp[0] as usize].as_dvec3() + pos[sharp[1] as usize].as_dvec3()) / 6.0
            } else if sharp.len() > 2 {
                p
            } else if manifold_interior {
                let nf = valence as f64;
                let se: DVec3 = nbrs[v].iter().map(|&o| pos[o as usize].as_dvec3()).sum();
                (nf * nf * p + 4.0 * se + diag_sum[v]) / (nf * (nf + 5.0))
            } else if boundary[v].len() == 2 && valence == 2 + (faces[v] as usize).saturating_sub(1) {
                let b = &boundary[v];
                (4.0 * p + pos[b[0] as usize].as_dvec3() + pos[b[1] as usize].as_dvec3()) / 6.0
            } else {
                p
            };
            out.as_vec3()
        })
        .collect()
}

/// Most extra steps [`settled_limit`] spends on finite creases, and the refined-quad count it
/// will not go beyond.
const SETTLE_MAX_STEPS: u32 = 3;
const SETTLE_QUAD_BUDGET: usize = 4_000_000;

/// Limit positions of a mesh whose creases may still be finite. The mesh is refined (creases
/// decay one step each) until no finite crease is left, so the limit masks only ever meet
/// infinite creases or none; vertices keep their index through a step, so the first `pos.len()`
/// refined limit positions belong to the original vertices. Finite creases that outlast the
/// step budget are treated as infinite.
pub fn settled_limit(pos: &[Vec3], quads: &[[u32; 4]], creases: &HashMap<(u32, u32), f32>) -> Vec<Vec3> {
    let nv = pos.len();
    let (mut p, mut q, mut c) = (pos.to_vec(), quads.to_vec(), creases.clone());
    let mut steps = 0;
    while c.values().any(|&s| s > 0.0 && s < crate::cage::SHARPNESS_INFINITE)
        && steps < SETTLE_MAX_STEPS
        && q.len() * 4 <= SETTLE_QUAD_BUDGET
    {
        let faces: Vec<Vec<u32>> = q.iter().map(|f| f.to_vec()).collect();
        let (np, nq, nc) = subdivide_creased(&p, &faces, &c);
        p = np;
        q = nq;
        c = nc.into_iter().collect();
        steps += 1;
    }
    let mut lim = limit_positions_creased(&p, &q, &c);
    lim.truncate(nv);
    lim
}

/// Exact limit tangent-plane normal of every manifold interior vertex (Halstead's tangent masks);
/// `None` for boundary or non-manifold vertices. Every patch meeting at a vertex must put its
/// neighbouring control points on this plane, otherwise the patches' normals disagree there and
/// the surface shows a crease (visible at the corners of a cube).
pub fn limit_normals(pos: &[Vec3], quads: &[[u32; 4]]) -> Vec<Option<Vec3>> {
    limit_normals_with(pos, quads, diag_ratio)
}

/// Weight of the face-diagonal point relative to the edge point in the tangent mask, valence `n`.
fn diag_ratio(n: usize) -> f64 {
    let c = (std::f64::consts::PI / n as f64).cos();
    1.0 / (c + (4.0 + c * c).sqrt())
}

/// Faces around every vertex in ring order, as (e_prev, e_next, diagonal) with `e_next` of one
/// face equal to `e_prev` of the next. `None` for boundary or non-manifold vertices.
fn rings(n: usize, quads: &[[u32; 4]]) -> Vec<Option<Vec<(u32, u32, u32)>>> {
    let mut around: Vec<Vec<(u32, u32, u32)>> = vec![vec![]; n];
    for q in quads {
        for k in 0..4 {
            around[q[k] as usize].push((q[(k + 3) % 4], q[(k + 1) % 4], q[(k + 2) % 4]));
        }
    }
    around
        .iter()
        .map(|faces| {
            let val = faces.len();
            if val < 3 {
                return None;
            }
            let mut ring = vec![faces[0]];
            for _ in 1..val {
                let b = ring.last()?.1;
                ring.push(*faces.iter().find(|f| f.0 == b)?);
            }
            (ring.last()?.1 == ring[0].0).then_some(ring)
        })
        .collect()
}

#[doc(hidden)]
pub fn limit_normals_with(pos: &[Vec3], quads: &[[u32; 4]], ratio: impl Fn(usize) -> f64) -> Vec<Option<Vec3>> {
    rings(pos.len(), quads)
        .into_iter()
        .map(|ring| {
            let ring = ring?;
            let val = ring.len();
            let (mut t1, mut t2) = (DVec3::ZERO, DVec3::ZERO);
            let r = ratio(val);
            for (i, &(e, _, d)) in ring.iter().enumerate() {
                let a = std::f64::consts::TAU * i as f64 / val as f64;
                let ad = a + std::f64::consts::PI / val as f64;
                let (pe, pd) = (pos[e as usize].as_dvec3(), pos[d as usize].as_dvec3());
                t1 += a.cos() * pe + r * ad.cos() * pd;
                t2 += a.sin() * pe + r * ad.sin() * pd;
            }
            let nrm = t1.cross(t2);
            (nrm.length() > 1e-20).then(|| nrm.normalize().as_vec3())
        })
        .collect()
}

/// Reference normals from the ring of already-limited neighbours (accurate on a deep refinement).
pub fn limit_normals_ring(pos: &[Vec3], quads: &[[u32; 4]], lim: &[Vec3]) -> Vec<Option<Vec3>> {
    let _ = pos;
    rings(lim.len(), quads)
        .into_iter()
        .enumerate()
        .map(|(v, ring)| {
            let ring = ring?;
            let c = lim[v].as_dvec3();
            let mut n = DVec3::ZERO;
            for &(e, en, _) in &ring {
                n += (lim[e as usize].as_dvec3() - c).cross(lim[en as usize].as_dvec3() - c);
            }
            (n.length() > 1e-20).then(|| n.normalize().as_vec3())
        })
        .collect()
}

fn bern(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t]
}

/// Solve the 4x4 system `m x = rhs` (Gauss-Jordan with partial pivoting). `m` is symmetric
/// positive definite here; a singular matrix returns `None`.
fn solve4(mut m: [[f64; 4]; 4], mut rhs: [DVec3; 4]) -> Option<[DVec3; 4]> {
    for c in 0..4 {
        let piv = (c..4).max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs()))?;
        if m[piv][c].abs() < 1e-12 {
            return None;
        }
        m.swap(c, piv);
        rhs.swap(c, piv);
        let d = m[c][c];
        for k in 0..4 {
            m[c][k] /= d;
        }
        rhs[c] /= d;
        for r in 0..4 {
            if r != c {
                let f = m[r][c];
                for k in 0..4 {
                    m[r][k] -= f * m[c][k];
                }
                let t = rhs[c];
                rhs[r] -= f * t;
            }
        }
    }
    Some(rhs)
}

/// Least-squares cubic through `s[0]..=s[m]` (uniform parameter), end points fixed.
fn fit_edge(s: &[DVec3]) -> [DVec3; 4] {
    let m = s.len() - 1;
    let (e0, e3) = (s[0], s[m]);
    let (mut a11, mut a12, mut a22) = (0.0, 0.0, 0.0);
    let (mut r1, mut r2) = (DVec3::ZERO, DVec3::ZERO);
    for (k, &sk) in s.iter().enumerate() {
        let b = bern(k as f64 / m as f64);
        let r = sk - b[0] * e0 - b[3] * e3;
        a11 += b[1] * b[1];
        a12 += b[1] * b[2];
        a22 += b[2] * b[2];
        r1 += b[1] * r;
        r2 += b[2] * r;
    }
    let det = a11 * a22 - a12 * a12;
    let e1 = (a22 * r1 - a12 * r2) / det;
    let e2 = (a11 * r2 - a12 * r1) / det;
    [e0, e1, e2, e3]
}

/// Solve `a x = b` (Gauss-Jordan, partial pivoting); `None` when singular.
fn solve_n(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let piv = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[piv][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, piv);
        b.swap(c, piv);
        let d = a[c][c];
        for k in 0..n {
            a[c][k] /= d;
        }
        b[c] /= d;
        for r in 0..n {
            if r != c {
                let f = a[r][c];
                if f != 0.0 {
                    for k in 0..n {
                        let t = a[c][k];
                        a[r][k] -= f * t;
                    }
                    let t = b[c];
                    b[r] -= f * t;
                }
            }
        }
    }
    Some(b)
}

/// Two unit vectors spanning the plane with normal `n`.
fn plane_basis(n: DVec3) -> [DVec3; 2] {
    let h = if n.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
    let u = n.cross(h).normalize();
    [u, n.cross(u).normalize()]
}

/// Least-squares cubic through `s[0]..=s[m]` (uniform parameter), end points fixed. When a
/// limit tangent-plane normal is given for an end, the control point next to that end is kept
/// in that plane (through the end point), so all patches meeting there share the tangent plane.
fn fit_edge_planes(s: &[DVec3], n0: Option<DVec3>, n1: Option<DVec3>) -> [DVec3; 4] {
    if n0.is_none() && n1.is_none() {
        return fit_edge(s);
    }
    let m = s.len() - 1;
    let (e0, e3) = (s[0], s[m]);
    let free = [DVec3::X, DVec3::Y, DVec3::Z];
    let basis = |n: Option<DVec3>| -> Vec<DVec3> { n.map_or(free.to_vec(), |n| plane_basis(n).to_vec()) };
    let (b0, b1) = (basis(n0), basis(n1));
    // Unknown vector: coefficients along b0 (for e1 - e0) then along b1 (for e2 - e3).
    let dirs: Vec<(usize, DVec3)> = b0.iter().map(|&d| (1usize, d)).chain(b1.iter().map(|&d| (2usize, d))).collect();
    let nu = dirs.len();
    let mut mat = vec![vec![0.0; nu]; nu];
    let mut rhs = vec![0.0; nu];
    for (k, &sk) in s.iter().enumerate() {
        let bk = bern(k as f64 / m as f64);
        let r = sk - (bk[0] + bk[1]) * e0 - (bk[2] + bk[3]) * e3;
        for (i, &(wi, di)) in dirs.iter().enumerate() {
            rhs[i] += bk[wi] * di.dot(r);
            for (j, &(wj, dj)) in dirs.iter().enumerate() {
                mat[i][j] += bk[wi] * bk[wj] * di.dot(dj);
            }
        }
    }
    let Some(x) = solve_n(mat, rhs) else { return fit_edge(s) };
    let (mut e1, mut e2) = (e0, e3);
    for (i, &(w, d)) in dirs.iter().enumerate() {
        if w == 1 {
            e1 += x[i] * d;
        } else {
            e2 += x[i] * d;
        }
    }
    [e0, e1, e2, e3]
}

/// The fitted edge curve for samples running from vertex `from` to vertex `to`, with the limit
/// normals `nf` / `nt` at those vertices. The fit always runs in the canonical direction (low
/// vertex index to high), so both faces sharing the edge compute bit-identical control points.
fn edge_curve(samples: &[DVec3], from: u32, to: u32, nf: Option<DVec3>, nt: Option<DVec3>) -> [DVec3; 4] {
    if from <= to {
        fit_edge_planes(samples, nf, nt)
    } else {
        let rev: Vec<DVec3> = samples.iter().rev().copied().collect();
        let mut c = fit_edge_planes(&rev, nt, nf);
        c.reverse();
        c
    }
}

/// Refine `levels` Catmull-Clark steps, remembering where every refined quad sits inside its
/// original quad. `subdivide` emits the four children of quad i at 4i..4i+4: child j keeps
/// corner j of the parent, then the next edge point, the face point and the previous edge point.
/// Returns positions, quads, the original quad of each, and each corner's (u, v) in units of
/// 1 / 2^levels.
#[allow(clippy::type_complexity)]
fn refine_tracked(
    cage: &Cage,
    levels: u32,
) -> (Vec<Vec3>, Vec<[u32; 4]>, Vec<u32>, Vec<[[u32; 2]; 4]>, HashMap<(u32, u32), f32>) {
    let mut creases = cage.crease_map();
    let mut pos = cage.pos.clone();
    let mut quads = cage.quads.clone();
    let mut face_of: Vec<u32> = (0..quads.len() as u32).collect();
    let mut uv: Vec<[[u32; 2]; 4]> = vec![[[0, 0], [1, 0], [1, 1], [0, 1]]; quads.len()];
    for _ in 0..levels {
        let faces: Vec<Vec<u32>> = quads.iter().map(|q| q.to_vec()).collect();
        let (np, nq, nc) = subdivide_creased(&pos, &faces, &creases);
        creases = nc.into_iter().collect();
        debug_assert_eq!(nq.len(), quads.len() * 4);
        let mut nuv = Vec::with_capacity(nq.len());
        let mut nface = Vec::with_capacity(nq.len());
        for (qi, c) in uv.iter().enumerate() {
            let add = |a: [u32; 2], b: [u32; 2]| [a[0] + b[0], a[1] + b[1]];
            for j in 0..4 {
                let (cj, cn, cp) = (c[j], c[(j + 1) % 4], c[(j + 3) % 4]);
                nuv.push([[cj[0] * 2, cj[1] * 2], add(cj, cn), add(c[0], c[2]), add(cp, cj)]);
                nface.push(face_of[qi]);
            }
        }
        pos = np;
        quads = nq;
        uv = nuv;
        face_of = nface;
    }
    (pos, quads, face_of, uv, creases)
}

/// Per-patch worst distance between the patch surface and the exact limit points of a
/// `levels`-step refinement (a check of [`build`]'s fit, independent of the fit's own samples).
pub fn reference_error(cage: &Cage, patches: &[PatchCtrl], levels: u32) -> Vec<f32> {
    let (pos, quads, face_of, uv, creases) = refine_tracked(cage, levels);
    let lim = settled_limit(&pos, &quads, &creases);
    let m = (1u32 << levels) as f32;
    let mut err = vec![0.0f32; patches.len()];
    for (qi, q) in quads.iter().enumerate() {
        let f = face_of[qi] as usize;
        for k in 0..4 {
            let e = (eval(&patches[f], uv[qi][k][0] as f32 / m, uv[qi][k][1] as f32 / m) - lim[q[k] as usize]).length();
            err[f] = err[f].max(e);
        }
    }
    err
}

/// Build one bicubic limit patch per quad of `cage`, or `None` if the cage is too big for the
/// refinement budget.
pub fn build(cage: &Cage) -> Option<Vec<PatchCtrl>> {
    let levels = levels_for(cage.quads.len())?;
    let m = 1usize << levels;
    let w = m + 1;

    let (pos, quads, face_of, uv, creases) = refine_tracked(cage, levels);
    let lim = settled_limit(&pos, &quads, &creases);
    let mut normals: Vec<Option<DVec3>> = limit_normals(&cage.pos, &cage.quads).into_iter().map(|n| n.map(|v| v.as_dvec3())).collect();
    // A vertex on a crease has no single tangent plane (each side of the crease has its own), so
    // its patches are not pinned to one.
    for &((a, b), sharp) in &cage.creases {
        if sharp > 0.0 {
            normals[a as usize] = None;
            normals[b as usize] = None;
        }
    }

    // grid[face][i * w + j] = refined vertex at (u, v) = (i/m, j/m) of that face.
    let mut grid = vec![u32::MAX; cage.quads.len() * w * w];
    for (qi, q) in quads.iter().enumerate() {
        let base = face_of[qi] as usize * w * w;
        for k in 0..4 {
            grid[base + uv[qi][k][0] as usize * w + uv[qi][k][1] as usize] = q[k];
        }
    }
    if grid.contains(&u32::MAX) {
        return None;
    }
    let sample = |f: usize, i: usize, j: usize| lim[grid[f * w * w + i * w + j] as usize].as_dvec3();

    // Normal-equation inverse for the 4 interior control points (depends on m only).
    let phi = |i: usize, j: usize| {
        let (bu, bv) = (bern(i as f64 / m as f64), bern(j as f64 / m as f64));
        [bu[1] * bv[1], bu[1] * bv[2], bu[2] * bv[1], bu[2] * bv[2]]
    };
    let mut mat = [[0.0f64; 4]; 4];
    for i in 0..w {
        for j in 0..w {
            let p = phi(i, j);
            for a in 0..4 {
                for b in 0..4 {
                    mat[a][b] += p[a] * p[b];
                }
            }
        }
    }

    let mut out = Vec::with_capacity(cage.quads.len());
    for (f, q) in cage.quads.iter().enumerate() {
        let along = |pts: Vec<DVec3>, from: u32, to: u32| edge_curve(&pts, from, to, normals[from as usize], normals[to as usize]);
        // The four sides, each from its start corner to the next corner.
        let e0 = along((0..w).map(|i| sample(f, i, 0)).collect(), q[0], q[1]);
        let e1 = along((0..w).map(|j| sample(f, m, j)).collect(), q[1], q[2]);
        let e2 = along((0..w).map(|i| sample(f, m - i, m)).collect(), q[2], q[3]);
        let e3 = along((0..w).map(|j| sample(f, 0, m - j)).collect(), q[3], q[0]);

        let mut p = [DVec3::ZERO; 16];
        for t in 0..4 {
            p[t * 4] = e0[t]; // v = 0, u = t/3
            p[12 + t] = e1[t]; // u = 1, v = t/3
            p[(3 - t) * 4 + 3] = e2[t]; // v = 1, u = 1 - t/3
            p[3 - t] = e3[t]; // u = 0, v = 1 - t/3
        }

        // Interior points: least squares on the grid, boundary terms moved to the right side.
        let mut rhs = [DVec3::ZERO; 4];
        for i in 0..w {
            for j in 0..w {
                let (bu, bv) = (bern(i as f64 / m as f64), bern(j as f64 / m as f64));
                let mut r = sample(f, i, j);
                for a in 0..4 {
                    for b in 0..4 {
                        if !(1..=2).contains(&a) || !(1..=2).contains(&b) {
                            r -= bu[a] * bv[b] * p[a * 4 + b];
                        }
                    }
                }
                let ph = phi(i, j);
                for k in 0..4 {
                    rhs[k] += ph[k] * r;
                }
            }
        }
        let mut x = solve4(mat, rhs)?;
        // Keep the points next to each corner in that corner's limit tangent plane: minimise
        // the fit error subject to n_k . (x_k - corner_k) = 0 (KKT with the 4x4 normal matrix G).
        let cons: Vec<(usize, DVec3, DVec3)> = [(0usize, q[0], p[0]), (1, q[3], p[3]), (2, q[1], p[12]), (3, q[2], p[15])]
            .into_iter()
            .filter_map(|(k, v, corner)| normals[v as usize].map(|n| (k, n, corner)))
            .collect();
        if !cons.is_empty() {
            let cols: Vec<Vec<f64>> = (0..4)
                .map(|c| solve_n(mat.iter().map(|r| r.to_vec()).collect(), (0..4).map(|r| (r == c) as u8 as f64).collect()))
                .collect::<Option<_>>()?;
            let g = |i: usize, j: usize| cols[j][i];
            let nc = cons.len();
            let mut a = vec![vec![0.0; nc]; nc];
            let mut viol = vec![0.0; nc];
            for (i, &(ki, ni, ci)) in cons.iter().enumerate() {
                viol[i] = ni.dot(x[ki] - ci);
                for (j, &(kj, nj, _)) in cons.iter().enumerate() {
                    a[i][j] = g(ki, kj) * ni.dot(nj);
                }
            }
            let lam = solve_n(a, viol)?;
            for j in 0..4 {
                for (k, &(kk, nk, _)) in cons.iter().enumerate() {
                    x[j] -= g(j, kk) * lam[k] * nk;
                }
            }
        }
        p[5] = x[0];
        p[6] = x[1];
        p[9] = x[2];
        p[10] = x[3];
        out.push(p.map(|v| v.as_vec3()));
    }
    Some(out)
}

/// Evaluate a patch (CPU twin of the shader's `eval_exact`).
pub fn eval(c: &PatchCtrl, u: f32, v: f32) -> Vec3 {
    let (bu, bv) = (bern(u as f64), bern(v as f64));
    let mut p = DVec3::ZERO;
    for a in 0..4 {
        for b in 0..4 {
            p += bu[a] * bv[b] * c[a * 4 + b].as_dvec3();
        }
    }
    p.as_vec3()
}

/// The control points as the raw `f32` triples the shaders read (3 floats per point).
pub fn ctrl_floats(patches: &[PatchCtrl]) -> Vec<f32> {
    let mut v = Vec::with_capacity(patches.len() * 48);
    for p in patches {
        for c in p {
            v.extend_from_slice(&c.to_array());
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_geometry::Mesh;

    fn cube() -> Cage {
        Cage::from_mesh(&Mesh::cube(1.0)).unwrap()
    }

    /// Periodic nu x nv torus quad mesh: every vertex has valence 4.
    fn torus(nu: usize, nv: usize) -> Cage {
        let mut pos = vec![];
        for i in 0..nu {
            for j in 0..nv {
                let (a, b) = (i as f32 / nu as f32 * std::f32::consts::TAU, j as f32 / nv as f32 * std::f32::consts::TAU);
                let r = 2.0 + 0.8 * b.cos();
                pos.push(Vec3::new(r * a.cos(), r * a.sin(), 0.8 * b.sin()));
            }
        }
        let id = |i: usize, j: usize| ((i % nu) * nv + j % nv) as u32;
        let mut quads = vec![];
        for i in 0..nu {
            for j in 0..nv {
                quads.push([id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)]);
            }
        }
        Cage::from_quads(pos, quads).unwrap()
    }

    /// Uniform cubic B-spline -> Bezier, 1-D: control points b0..b3 give Bezier points a0..a3.
    fn bspline_to_bezier(b: [DVec3; 4]) -> [DVec3; 4] {
        [(b[0] + 4.0 * b[1] + b[2]) / 6.0, (4.0 * b[1] + 2.0 * b[2]) / 6.0, (2.0 * b[1] + 4.0 * b[2]) / 6.0, (b[1] + 4.0 * b[2] + b[3]) / 6.0]
    }

    #[test]
    fn budget_picks_deeper_levels_for_smaller_cages() {
        assert_eq!(levels_for(6), Some(4));
        assert_eq!(levels_for(REFINED_QUAD_BUDGET / 16), Some(2));
        assert_eq!(levels_for(REFINED_QUAD_BUDGET), None);
    }

    #[test]
    fn cube_corner_limit_point_is_half_the_corner() {
        let c = cube();
        let lim = limit_positions(&c.pos, &c.quads);
        for (p, l) in c.pos.iter().zip(&lim) {
            assert!((*l - *p * 0.5).length() < 1e-6, "{p:?} -> {l:?}");
        }
    }

    #[test]
    fn regular_patches_equal_the_uniform_bspline_exactly() {
        let c = torus(8, 8);
        let patches = build(&c).unwrap();
        let (nu, nv) = (8usize, 8usize);
        let id = |i: i64, j: i64| (i.rem_euclid(nu as i64) as usize) * nv + j.rem_euclid(nv as i64) as usize;
        let mut worst = 0.0f64;
        for i in 0..nu {
            for j in 0..nv {
                let f = i * nv + j;
                // Cage quad f is [id(i,j), id(i+1,j), id(i+1,j+1), id(i,j+1)]: u along +i, v along +j.
                let b = |di: i64, dj: i64| c.pos[id(i as i64 + di, j as i64 + dj)].as_dvec3();
                let mut rows = [[DVec3::ZERO; 4]; 4];
                for a in 0..4 {
                    let line = bspline_to_bezier([b(a as i64 - 1, -1), b(a as i64 - 1, 0), b(a as i64 - 1, 1), b(a as i64 - 1, 2)]);
                    rows[a] = line;
                }
                for bj in 0..4 {
                    let col = bspline_to_bezier([rows[0][bj], rows[1][bj], rows[2][bj], rows[3][bj]]);
                    for a in 0..4 {
                        worst = worst.max((col[a] - patches[f][a * 4 + bj].as_dvec3()).length());
                    }
                }
            }
        }
        assert!(worst < 1e-4, "regular patches should be exact, worst control-point error {worst}");
    }

    #[test]
    fn cube_surface_shrinks_to_a_sphere_like_blender() {
        let c = cube();
        let patches = build(&c).unwrap();
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in &patches {
            for i in 0..=16 {
                for j in 0..=16 {
                    let r = eval(p, i as f32 / 16.0, j as f32 / 16.0).length();
                    lo = lo.min(r);
                    hi = hi.max(r);
                }
            }
        }
        // True Catmull-Clark limit on the +-1 cube: radius 0.84 .. 0.87 (the old surface: 1.50 .. 1.77).
        assert!(lo > 0.83 && hi < 0.88, "radius range {lo}..{hi}");
    }

    #[test]
    fn patches_match_a_much_finer_reference_everywhere() {
        // Reference: 6 levels of refinement, exact limit points. Fit used 4 levels, so every
        // sample here that is not a multiple of 1/16 was not seen by the fit.
        for (name, c, tol) in [("cube", cube(), 0.035f32), ("torus", torus(8, 8), 1e-4), ("octahedron", oct(), 0.007), ("cube refined once", cube().refine().unwrap(), 0.007), ("cube refined twice", cube().refine().unwrap().refine().unwrap(), 0.002)] {
            let patches = build(&c).unwrap();
            let mut pos = c.pos.clone();
            let mut quads = c.quads.clone();
            let mut face_of: Vec<usize> = (0..quads.len()).collect();
            let mut uv: Vec<[[u32; 2]; 4]> = vec![[[0, 0], [1, 0], [1, 1], [0, 1]]; quads.len()];
            for _ in 0..6 {
                let faces: Vec<Vec<u32>> = quads.iter().map(|q| q.to_vec()).collect();
                let (np, nq, _) = subdivide_creased(&pos, &faces, &HashMap::new());
                let mut nuv = vec![];
                let mut nf = vec![];
                for (qi, cc) in uv.iter().enumerate() {
                    for j in 0..4 {
                        let (cj, cn, cp) = (cc[j], cc[(j + 1) % 4], cc[(j + 3) % 4]);
                        nuv.push([[cj[0] * 2, cj[1] * 2], [cj[0] + cn[0], cj[1] + cn[1]], [cc[0][0] + cc[2][0], cc[0][1] + cc[2][1]], [cp[0] + cj[0], cp[1] + cj[1]]]);
                        nf.push(face_of[qi]);
                    }
                }
                pos = np;
                quads = nq;
                uv = nuv;
                face_of = nf;
            }
            let lim = limit_positions(&pos, &quads);
            let m = 64.0f32;
            let mut worst = 0.0f32;
            let mut size = 0.0f32;
            for (qi, q) in quads.iter().enumerate() {
                for k in 0..4 {
                    let (u, v) = (uv[qi][k][0] as f32 / m, uv[qi][k][1] as f32 / m);
                    let e = (eval(&patches[face_of[qi]], u, v) - lim[q[k] as usize]).length();
                    worst = worst.max(e);
                    size = size.max(lim[q[k] as usize].length());
                }
            }
            assert!(worst < tol * size, "{name}: worst error {worst} of size {size}");
        }
    }

    fn oct() -> Cage {
        let pos = vec![Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        let tris: [&[u32]; 8] = [&[0, 2, 4], &[2, 1, 4], &[1, 3, 4], &[3, 0, 4], &[2, 0, 5], &[1, 2, 5], &[3, 1, 5], &[0, 3, 5]];
        Cage::from_mesh(&Mesh::from_polygons(pos, &tris).unwrap()).unwrap()
    }

    #[test]
    fn neighbouring_patches_share_bit_identical_boundary_curves() {
        for c in [cube(), oct(), torus(6, 5)] {
            let patches = build(&c).unwrap();
            let mut seen: HashMap<(u32, u32), [Vec3; 4]> = HashMap::new();
            for (f, q) in c.quads.iter().enumerate() {
                let p = &patches[f];
                let sides: [([usize; 4], u32, u32); 4] = [
                    ([0, 4, 8, 12], q[0], q[1]),
                    ([12, 13, 14, 15], q[1], q[2]),
                    ([15, 11, 7, 3], q[2], q[3]),
                    ([3, 2, 1, 0], q[3], q[0]),
                ];
                for (idx, a, b) in sides {
                    let mut pts = idx.map(|i| p[i]);
                    if a > b {
                        pts.reverse();
                    }
                    let key = (a.min(b), a.max(b));
                    if let Some(prev) = seen.insert(key, pts) {
                        assert_eq!(prev, pts, "edge {key:?} differs between its two patches");
                    }
                }
            }
        }
    }

    #[test]
    fn corner_control_points_are_the_limit_points() {
        let c = oct();
        let patches = build(&c).unwrap();
        let lim = limit_positions(&c.pos, &c.quads);
        for (f, q) in c.quads.iter().enumerate() {
            for (k, idx) in [0usize, 12, 15, 3].into_iter().enumerate() {
                assert!((patches[f][idx] - lim[q[k] as usize]).length() < 1e-5);
            }
        }
    }

    #[test]
    fn open_surface_still_builds() {
        let pos = (0..9).map(|i| Vec3::new((i % 3) as f32, (i / 3) as f32, 0.0)).collect();
        let quads = vec![[0, 1, 4, 3], [1, 2, 5, 4], [3, 4, 7, 6], [4, 5, 8, 7]];
        let c = Cage::from_quads(pos, quads).unwrap();
        let patches = build(&c).unwrap();
        for p in &patches {
            assert!(p.iter().all(|v| v.is_finite() && v.z.abs() < 1e-5));
        }
    }

    #[test]
    fn patches_sharing_a_corner_agree_on_its_normal() {
        // The corner of a cube is a valence-3 extraordinary vertex: three patches meet there
        // and used to disagree by ~46 degrees, a visible Y-shaped crease.
        let mut skew = cube();
        for (i, p) in skew.pos.iter_mut().enumerate() {
            *p += Vec3::new((i as f32 * 1.7).sin(), (i as f32 * 2.3).cos(), (i as f32 * 0.9).sin()) * 0.3;
        }
        for (name, c) in [("cube", cube()), ("skewed cube", skew), ("octahedron", oct()), ("cube refined once", cube().refine().unwrap())] {
            let patches = build(&c).unwrap();
            let want = limit_normals(&c.pos, &c.quads);
            for (f, q) in c.quads.iter().enumerate() {
                let p = &patches[f];
                // (corner, the two control points next to it along u and v)
                for (k, (c0, a, b)) in [(0usize, 4usize, 1usize), (12, 8, 13), (15, 11, 14), (3, 2, 7)].into_iter().enumerate() {
                    let n = (p[a] - p[c0]).cross(p[b] - p[c0]).normalize();
                    let w = want[q[k] as usize].unwrap();
                    let ang = n.dot(w).abs().clamp(0.0, 1.0).acos().to_degrees();
                    assert!(ang < 0.5, "{name}: face {f} corner {k} normal is {ang} degrees off the limit tangent plane");
                }
            }
        }
    }
}
