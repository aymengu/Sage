//! Join modifier, boolean half (headless, tested): **Union** and **Difference** of two closed, outward-wound meshes, cut exactly
//! along the line where their surfaces cross.
//!
//! How it works (small and plain on purpose):
//! 1. A face that no face of the other mesh crosses is kept whole (a quad stays a quad).
//! 2. A face that is crossed is fanned into triangles; for every crossing segment the triangle is cut by the plane that holds
//!    the segment and stands on the triangle, so no piece ever straddles the crossing line.
//! 3. Every piece (and every whole face) is kept or dropped by whether its middle lies inside the other mesh (ray parity).
//! 4. Points are welded, points that now lie on the edge of a neighbouring polygon are inserted into it (no cracks), and
//!    collapsed faces are dropped.
//!
//! Limits (README Handoff): both meshes must be closed; faces lying exactly in the same plane as a face of the other mesh are not
//! handled (offset them a little); concave n-gons are fanned, so they must be convex; the cut adds extra edges across the
//! pieces (not yet re-meshed into clean quads), and there is no bevel yet.

use std::collections::HashMap;

type P = [f64; 3];

/// Which part of the two meshes is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    /// Everything outside the other mesh, from both.
    Union,
    /// The first mesh outside the second, plus the second's inside, turned round (the second is carved out of the first).
    Difference,
}

fn sub(a: P, b: P) -> P { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn add(a: P, b: P) -> P { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn mul(a: P, k: f64) -> P { [a[0] * k, a[1] * k, a[2] * k] }
fn dot(a: P, b: P) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: P, b: P) -> P { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn len(a: P) -> f64 { dot(a, a).sqrt() }

struct Soup {
    /// Polygons with their own corner positions (welded at the end).
    polys: Vec<Vec<P>>,
    /// Which mesh each polygon came from (0 = first, 1 = second); the seam runs where the two meet.
    tags: Vec<u8>,
}

struct Side<'a> {
    pos: Vec<P>,
    faces: &'a [Vec<usize>],
    /// Triangles (corner positions) of every face, fan order.
    tris: Vec<[P; 3]>,
    /// Which face each triangle came from.
    owner: Vec<usize>,
    lo: P,
    hi: P,
}

impl<'a> Side<'a> {
    fn new(pos: &[[f32; 3]], faces: &'a [Vec<usize>]) -> Side<'a> {
        let pos: Vec<P> = pos.iter().map(|p| [p[0] as f64, p[1] as f64, p[2] as f64]).collect();
        let (mut tris, mut owner) = (vec![], vec![]);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in &pos {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        for (fi, f) in faces.iter().enumerate() {
            if f.len() < 3 || f.iter().any(|v| *v >= pos.len()) {
                continue;
            }
            for k in 1..f.len() - 1 {
                tris.push([pos[f[0]], pos[f[k]], pos[f[k + 1]]]);
                owner.push(fi);
            }
        }
        Side { pos, faces, tris, owner, lo, hi }
    }

    fn scale(&self) -> f64 {
        len(sub(self.hi, self.lo)).max(1e-9)
    }

    /// Is `p` inside the closed mesh? Parity of the hits of a ray in an odd direction.
    fn inside(&self, p: P) -> bool {
        let d = {
            let v = [0.5773, 0.3711, 0.7311];
            let l = len(v);
            mul(v, 1.0 / l)
        };
        let mut hits = 0;
        for t in &self.tris {
            let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
            let h = cross(d, e2);
            let a = dot(e1, h);
            if a.abs() < 1e-14 {
                continue;
            }
            let f = 1.0 / a;
            let s = sub(p, t[0]);
            let u = f * dot(s, h);
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = cross(s, e1);
            let v = f * dot(d, q);
            if v < 0.0 || u + v > 1.0 {
                continue;
            }
            if f * dot(e2, q) > 1e-12 {
                hits += 1;
            }
        }
        hits % 2 == 1
    }
}

fn plane_of(t: &[P; 3]) -> Option<(P, f64)> {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let l = len(n);
    if l < 1e-18 { return None; }
    let n = mul(n, 1.0 / l);
    Some((n, dot(n, t[0])))
}

/// The segment where triangle `b` crosses the plane of `a`, clipped to `a`. `None` when they do not cross (or lie in one plane).
fn crossing(a: &[P; 3], b: &[P; 3], eps: f64) -> Option<(P, P)> {
    let (n, d) = plane_of(a)?;
    let ds = [dot(n, b[0]) - d, dot(n, b[1]) - d, dot(n, b[2]) - d];
    if ds.iter().all(|x| *x > eps) || ds.iter().all(|x| *x < -eps) || ds.iter().all(|x| x.abs() <= eps) {
        return None;
    }
    // Points where b's edges meet the plane.
    let mut pts: Vec<P> = vec![];
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (di, dj) = (ds[i], ds[j]);
        if di.abs() <= eps {
            pts.push(b[i]);
        }
        if (di > eps && dj < -eps) || (di < -eps && dj > eps) {
            let t = di / (di - dj);
            pts.push(add(b[i], mul(sub(b[j], b[i]), t)));
        }
    }
    if pts.len() < 2 {
        return None;
    }
    // Farthest pair = the segment.
    let (mut p, mut q, mut best) = (pts[0], pts[1], -1.0);
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let l = len(sub(pts[i], pts[j]));
            if l > best { best = l; p = pts[i]; q = pts[j]; }
        }
    }
    if best <= eps { return None; }
    // Clip to a: keep the part with all three edge half-spaces (in a's plane, inside = left of each edge).
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let dir = sub(q, p);
    for i in 0..3 {
        let (u, v) = (a[i], a[(i + 1) % 3]);
        let en = cross(n, sub(v, u)); // points into the triangle for counter-clockwise a
        let (s0, ds) = (dot(en, sub(p, u)), dot(en, dir));
        if ds.abs() < 1e-18 {
            if s0 < -eps * len(en) { return None; }
        } else {
            let t = -s0 / ds;
            if ds > 0.0 { t0 = t0.max(t); } else { t1 = t1.min(t); }
        }
        if t0 > t1 { return None; }
    }
    let (p2, q2) = (add(p, mul(dir, t0)), add(p, mul(dir, t1)));
    (len(sub(q2, p2)) > eps).then_some((p2, q2))
}

/// Cuts convex polygon `poly` by the plane (n, d): returns the pieces on each side (empty when it does not cross).
fn cut(poly: &[P], n: P, d: f64, eps: f64) -> Option<(Vec<P>, Vec<P>)> {
    let ds: Vec<f64> = poly.iter().map(|p| dot(n, *p) - d).collect();
    if ds.iter().all(|x| *x >= -eps) || ds.iter().all(|x| *x <= eps) {
        return None;
    }
    let (mut front, mut back) = (vec![], vec![]);
    for i in 0..poly.len() {
        let j = (i + 1) % poly.len();
        let (pi, pj, di, dj) = (poly[i], poly[j], ds[i], ds[j]);
        if di >= -eps { front.push(pi); }
        if di <= eps { back.push(pi); }
        if (di > eps && dj < -eps) || (di < -eps && dj > eps) {
            let t = di / (di - dj);
            let m = add(pi, mul(sub(pj, pi), t));
            front.push(m);
            back.push(m);
        }
    }
    (front.len() >= 3 && back.len() >= 3).then_some((front, back))
}

fn centroid(poly: &[P]) -> P {
    let mut c = [0.0; 3];
    for p in poly { c = add(c, *p); }
    mul(c, 1.0 / poly.len() as f64)
}

/// Splits every face of `me` that `other` crosses; returns (polygons of faces left whole, pieces of cut faces).
fn split_side(me: &Side, other: &Side, eps: f64) -> (Vec<(usize, Vec<P>)>, Vec<Vec<P>>) {
    // Crossing segments per triangle of `me`.
    let mut segs: Vec<Vec<(P, P)>> = vec![vec![]; me.tris.len()];
    for (ti, t) in me.tris.iter().enumerate() {
        let (lo, hi) = (
            [t[0][0].min(t[1][0]).min(t[2][0]) - eps, t[0][1].min(t[1][1]).min(t[2][1]) - eps, t[0][2].min(t[1][2]).min(t[2][2]) - eps],
            [t[0][0].max(t[1][0]).max(t[2][0]) + eps, t[0][1].max(t[1][1]).max(t[2][1]) + eps, t[0][2].max(t[1][2]).max(t[2][2]) + eps],
        );
        for o in &other.tris {
            if (0..3).any(|k| o.iter().all(|p| p[k] < lo[k]) || o.iter().all(|p| p[k] > hi[k])) {
                continue;
            }
            if let Some(s) = crossing(t, o, eps) {
                segs[ti].push(s);
            }
        }
    }
    let mut cut_face = vec![false; me.faces.len()];
    for (ti, s) in segs.iter().enumerate() {
        if !s.is_empty() { cut_face[me.owner[ti]] = true; }
    }
    let mut whole = vec![];
    for (fi, f) in me.faces.iter().enumerate() {
        if !cut_face[fi] && f.len() >= 3 && f.iter().all(|v| *v < me.pos.len()) {
            whole.push((fi, f.iter().map(|v| me.pos[*v]).collect()));
        }
    }
    let mut pieces = vec![];
    for (ti, t) in me.tris.iter().enumerate() {
        if !cut_face[me.owner[ti]] { continue; }
        let Some((n, _)) = plane_of(t) else { continue };
        let mut polys: Vec<Vec<P>> = vec![t.to_vec()];
        for (p, q) in &segs[ti] {
            let cn = cross(sub(*q, *p), n);
            let l = len(cn);
            if l < 1e-18 { continue; }
            let cn = mul(cn, 1.0 / l);
            let cd = dot(cn, *p);
            let mut next = Vec::with_capacity(polys.len() + 1);
            for poly in polys {
                match cut(&poly, cn, cd, eps) {
                    Some((a, b)) => { next.push(a); next.push(b); }
                    None => next.push(poly),
                }
            }
            polys = next;
            if polys.len() > 256 { break; }
        }
        pieces.extend(polys);
    }
    (whole, pieces)
}

/// `a` op `b`. Positions in, polygons out. `max_work` bounds (triangles of a) x (triangles of b).
pub fn boolean(a_pos: &[[f32; 3]], a_faces: &[Vec<usize>], b_pos: &[[f32; 3]], b_faces: &[Vec<usize>], op: BoolOp, max_work: usize) -> Result<(Vec<[f32; 3]>, Vec<Vec<usize>>), String> {
    boolean_seam(a_pos, a_faces, b_pos, b_faces, op, max_work).map(|(p, f, _)| (p, f))
}

/// [`boolean`] that also returns the **seam**: the edges (low, high) where a face of `a` meets a face of `b`, i.e. the line
/// along which the two meshes were cut. A closed seam loop is what a bevel across the join runs along.
pub fn boolean_seam(a_pos: &[[f32; 3]], a_faces: &[Vec<usize>], b_pos: &[[f32; 3]], b_faces: &[Vec<usize>], op: BoolOp, max_work: usize) -> Result<(Vec<[f32; 3]>, Vec<Vec<usize>>, Vec<(usize, usize)>), String> {
    let (a, b) = (Side::new(a_pos, a_faces), Side::new(b_pos, b_faces));
    if a.tris.is_empty() || b.tris.is_empty() {
        return Err("both meshes need faces".into());
    }
    if a.tris.len().saturating_mul(b.tris.len()) > max_work {
        return Err("too many faces for a boolean".into());
    }
    let eps = 1e-9 * a.scale().max(b.scale()) + 1e-12;
    let mut soup = Soup { polys: vec![], tags: vec![] };
    for (side, other, is_a) in [(&a, &b, true), (&b, &a, false)] {
        let (whole, pieces) = split_side(side, other, eps);
        let keep = |poly: &Vec<P>| -> Option<bool> {
            // returns Some(flip)
            let inside = other.inside(centroid(poly));
            match (op, is_a) {
                (BoolOp::Union, _) => (!inside).then_some(false),
                (BoolOp::Difference, true) => (!inside).then_some(false),
                (BoolOp::Difference, false) => inside.then_some(true),
            }
        };
        for poly in whole.into_iter().map(|(_, p)| p).chain(pieces) {
            if let Some(flip) = keep(&poly) {
                let mut p = poly;
                if flip { p.reverse(); }
                soup.polys.push(p);
                soup.tags.push(if is_a { 0 } else { 1 });
            }
        }
    }
    let (pos, faces, tags) = finish(soup, eps.max(1e-7 * a.scale().max(b.scale())));
    let seam = seam_edges(&faces, &tags);
    Ok((pos, faces, seam))
}

/// Edges (low, high) used by exactly two faces whose tags differ.
fn seam_edges(faces: &[Vec<usize>], tags: &[u8]) -> Vec<(usize, usize)> {
    let mut by_edge: HashMap<(usize, usize), Vec<u8>> = HashMap::new();
    for (f, t) in faces.iter().zip(tags) {
        for i in 0..f.len() {
            let (a, c) = (f[i], f[(i + 1) % f.len()]);
            by_edge.entry((a.min(c), a.max(c))).or_default().push(*t);
        }
    }
    let mut seam: Vec<(usize, usize)> = by_edge.into_iter().filter(|(_, t)| t.len() == 2 && t[0] != t[1]).map(|(e, _)| e).collect();
    seam.sort_unstable();
    seam
}

/// Bevels `edges` of the mesh (width in the mesh's own units, `segments` rows, `round` = circular profile) with the edit
/// mesh's bevel. Every edge must have two faces and touch ordinary closed corners; otherwise the reason comes back.
pub fn bevel_edges(pos: &[[f32; 3]], faces: &[Vec<usize>], edges: &[(usize, usize)], width: f32, segments: usize, round: bool) -> Result<(Vec<[f32; 3]>, Vec<Vec<usize>>), String> {
    let mut m = crate::EditMesh { pos: pos.to_vec(), faces: faces.to_vec(), ..Default::default() };
    let mut sel = crate::Selection::default();
    sel.edges.extend(edges.iter().copied());
    m.bevel_with(&sel, width, segments, round)?;
    Ok((m.pos, m.faces))
}

/// Weld, insert points that lie on a neighbour's edge, drop collapsed faces, compact.
fn finish(soup: Soup, tol: f64) -> (Vec<[f32; 3]>, Vec<Vec<usize>>, Vec<u8>) {
    let key = |p: P| -> [i64; 3] { [(p[0] / tol).round() as i64, (p[1] / tol).round() as i64, (p[2] / tol).round() as i64] };
    let mut ids: HashMap<[i64; 3], usize> = HashMap::new();
    let mut pos: Vec<P> = vec![];
    let mut faces: Vec<Vec<usize>> = vec![];
    let mut tags: Vec<u8> = vec![];
    for (poly, tag) in soup.polys.iter().zip(&soup.tags) {
        let mut f: Vec<usize> = vec![];
        for p in poly {
            let id = *ids.entry(key(*p)).or_insert_with(|| { pos.push(*p); pos.len() - 1 });
            if f.last() != Some(&id) { f.push(id); }
        }
        while f.len() > 1 && f.first() == f.last() { f.pop(); }
        if f.len() >= 3 { faces.push(f); tags.push(*tag); }
    }
    // Spatial grid of the points for the edge insertion.
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in &pos { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
    let cell = (len(sub(hi, lo)) / (pos.len() as f64).cbrt().max(1.0)).max(tol * 4.0);
    let ck = |p: P| -> [i64; 3] { [(p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64, (p[2] / cell).floor() as i64] };
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, p) in pos.iter().enumerate() { grid.entry(ck(*p)).or_default().push(i); }
    let tol_on = tol * 2.0;
    for f in faces.iter_mut() {
        let mut out: Vec<usize> = Vec::with_capacity(f.len() + 2);
        for i in 0..f.len() {
            let (a, b) = (f[i], f[(i + 1) % f.len()]);
            out.push(a);
            let (pa, pb) = (pos[a], pos[b]);
            let (c0, c1) = (ck([pa[0].min(pb[0]) - tol_on, pa[1].min(pb[1]) - tol_on, pa[2].min(pb[2]) - tol_on]), ck([pa[0].max(pb[0]) + tol_on, pa[1].max(pb[1]) + tol_on, pa[2].max(pb[2]) + tol_on]));
            if (c1[0] - c0[0] + 1) * (c1[1] - c0[1] + 1) * (c1[2] - c0[2] + 1) > 4096 { continue; }
            let ab = sub(pb, pa);
            let l2 = dot(ab, ab);
            if l2 < 1e-30 { continue; }
            let mut on: Vec<(f64, usize)> = vec![];
            for x in c0[0]..=c1[0] { for y in c0[1]..=c1[1] { for z in c0[2]..=c1[2] {
                let Some(list) = grid.get(&[x, y, z]) else { continue };
                for &v in list {
                    if v == a || v == b { continue; }
                    let t = dot(sub(pos[v], pa), ab) / l2;
                    if t <= 1e-9 || t >= 1.0 - 1e-9 { continue; }
                    if len(sub(pos[v], add(pa, mul(ab, t)))) <= tol_on { on.push((t, v)); }
                }
            }}}
            on.sort_by(|p, q| p.0.total_cmp(&q.0));
            out.extend(on.into_iter().map(|(_, v)| v));
        }
        *f = out;
    }
    // Compact: only points still used.
    let mut remap = vec![usize::MAX; pos.len()];
    let mut out_pos: Vec<[f32; 3]> = vec![];
    for f in faces.iter_mut() {
        for v in f.iter_mut() {
            if remap[*v] == usize::MAX {
                remap[*v] = out_pos.len();
                out_pos.push([pos[*v][0] as f32, pos[*v][1] as f32, pos[*v][2] as f32]);
            }
            *v = remap[*v];
        }
    }
    (out_pos, faces, tags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cube(o: [f32; 3], s: f32) -> (Vec<[f32; 3]>, Vec<Vec<usize>>) {
        let p: Vec<[f32; 3]> = (0..8).map(|i| [o[0] + s * (i & 1) as f32, o[1] + s * ((i >> 1) & 1) as f32, o[2] + s * ((i >> 2) & 1) as f32]).collect();
        // outward quads
        let f = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]];
        (p, f)
    }

    fn volume(pos: &[[f32; 3]], faces: &[Vec<usize>]) -> f64 {
        let mut v = 0.0;
        for f in faces {
            for k in 1..f.len() - 1 {
                let (a, b, c) = (pos[f[0]], pos[f[k]], pos[f[k + 1]]);
                let (a, b, c) = ([a[0] as f64, a[1] as f64, a[2] as f64], [b[0] as f64, b[1] as f64, b[2] as f64], [c[0] as f64, c[1] as f64, c[2] as f64]);
                v += dot(a, cross(b, c)) / 6.0;
            }
        }
        v
    }

    /// Every edge shared by exactly two faces, once in each direction (a closed, consistently wound surface).
    fn closed(faces: &[Vec<usize>]) -> bool {
        let mut m: HashMap<(usize, usize), i32> = HashMap::new();
        for f in faces {
            for i in 0..f.len() {
                *m.entry((f[i], f[(i + 1) % f.len()])).or_default() += 1;
            }
        }
        m.iter().all(|((a, b), n)| *n == 1 && m.get(&(*b, *a)) == Some(&1))
    }

    #[test]
    fn cube_volume_helper_is_right() {
        let (p, f) = cube([0.0; 3], 1.0);
        assert!((volume(&p, &f) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn union_of_two_overlapping_cubes() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([0.5, 0.4, 0.3], 1.0);
        let (p, f) = boolean(&ap, &af, &bp, &bf, BoolOp::Union, 1 << 20).unwrap();
        let expect = 2.0 - 0.5 * 0.6 * 0.7;
        assert!((volume(&p, &f) - expect).abs() < 1e-4, "volume {} vs {}", volume(&p, &f), expect);
        assert!(closed(&f));
    }

    #[test]
    fn difference_carves_the_second_out_of_the_first() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([0.5, 0.4, 0.3], 1.0);
        let (p, f) = boolean(&ap, &af, &bp, &bf, BoolOp::Difference, 1 << 20).unwrap();
        let expect = 1.0 - 0.5 * 0.6 * 0.7;
        assert!((volume(&p, &f) - expect).abs() < 1e-4, "volume {} vs {}", volume(&p, &f), expect);
        assert!(closed(&f));
    }

    #[test]
    fn a_cube_inside_a_cube_leaves_a_cavity_or_nothing_new() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([0.3, 0.3, 0.3], 0.4);
        let (p, f) = boolean(&ap, &af, &bp, &bf, BoolOp::Union, 1 << 20).unwrap();
        assert!((volume(&p, &f) - 1.0).abs() < 1e-6);
        let (p, f) = boolean(&ap, &af, &bp, &bf, BoolOp::Difference, 1 << 20).unwrap();
        assert!((volume(&p, &f) - (1.0 - 0.064)).abs() < 1e-6);
    }

    #[test]
    fn apart_meshes_union_to_both() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([3.0, 0.0, 0.0], 1.0);
        let (p, f) = boolean(&ap, &af, &bp, &bf, BoolOp::Union, 1 << 20).unwrap();
        assert_eq!(f.len(), 12);
        assert!((volume(&p, &f) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn too_big_and_empty_are_refused() {
        let (ap, af) = cube([0.0; 3], 1.0);
        assert!(boolean(&ap, &af, &ap, &af, BoolOp::Union, 10).is_err());
        assert!(boolean(&ap, &[], &ap, &af, BoolOp::Union, 1 << 20).is_err());
    }

    #[test]
    fn sphere_and_cube_give_closed_results() {
        let sph = crate::quad_sphere(1.0, 2);
        let (cp, cf) = cube([0.4, -0.45, -0.4], 1.0);
        let vs = volume(&sph.pos, &sph.faces);
        for op in [BoolOp::Union, BoolOp::Difference] {
            let (p, f) = boolean(&sph.pos, &sph.faces, &cp, &cf, op, 1 << 22).unwrap();
            let v = volume(&p, &f);
            assert!(closed(&f), "{op:?} is not closed");
            match op {
                BoolOp::Union => assert!(v > vs && v < vs + 1.0, "union {v} vs sphere {vs}"),
                BoolOp::Difference => assert!(v < vs && v > vs - 1.0, "difference {v} vs sphere {vs}"),
            }
        }
    }

    #[test]
    fn the_seam_is_a_closed_loop_between_the_two_meshes() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([0.5, 0.4, 0.3], 1.0);
        let (p, f, seam) = boolean_seam(&ap, &af, &bp, &bf, BoolOp::Union, 1 << 20).unwrap();
        assert!(seam.len() >= 6, "seam has {} edges", seam.len());
        // Every point on the seam has exactly two seam edges: loops, no loose ends or forks.
        let mut deg: HashMap<usize, usize> = HashMap::new();
        for (a, c) in &seam {
            *deg.entry(*a).or_default() += 1;
            *deg.entry(*c).or_default() += 1;
        }
        assert!(deg.values().all(|d| *d == 2), "seam degrees {:?}", deg);
        assert!(closed(&f) && !p.is_empty());
        // Apart meshes have no seam.
        let (cp, cf) = cube([5.0, 0.0, 0.0], 1.0);
        let (_, _, none) = boolean_seam(&ap, &af, &cp, &cf, BoolOp::Union, 1 << 20).unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn bevel_along_the_seam_keeps_a_closed_surface() {
        let sph = crate::quad_sphere(1.0, 2);
        let (cp, cf) = cube([0.4, -0.45, -0.4], 1.0);
        for op in [BoolOp::Union, BoolOp::Difference] {
            let (p, f, seam) = boolean_seam(&sph.pos, &sph.faces, &cp, &cf, op, 1 << 22).unwrap();
            assert!(!seam.is_empty());
            let v0 = volume(&p, &f);
            match bevel_edges(&p, &f, &seam, 0.04, 3, true) {
                Ok((bp, bf)) => {
                    assert!(closed(&bf), "{op:?}: bevelled surface is not closed");
                    assert!(bf.len() > f.len(), "{op:?}: no rows were added");
                    let v1 = volume(&bp, &bf);
                    assert!((v1 - v0).abs() < 0.1 * v0.abs(), "{op:?}: volume {v1} vs {v0}");
                }
                Err(e) => panic!("{op:?}: bevel refused: {e}"),
            }
        }
    }

    #[test]
    fn bevel_along_the_seam_works_on_cubes_and_spheres_at_several_sizes() {
        let (ap, af) = cube([0.0; 3], 1.0);
        let (bp, bf) = cube([0.5, 0.4, 0.3], 1.0);
        let s1 = crate::quad_sphere(1.0, 2);
        let s2 = crate::quad_sphere(0.8, 2);
        let s2p: Vec<[f32; 3]> = s2.pos.iter().map(|p| [p[0] + 0.9, p[1], p[2]]).collect();
        let pairs = [("cubes", (&ap, &af), (&bp, &bf)), ("spheres", (&s1.pos, &s1.faces), (&s2p, &s2.faces))];
        for (name, a, b) in pairs {
            for op in [BoolOp::Union, BoolOp::Difference] {
                let (p, f, seam) = boolean_seam(a.0, a.1, b.0, b.1, op, 1 << 22).unwrap();
                for (w, s, round) in [(0.01, 1, false), (0.03, 3, true), (0.08, 4, true), (0.2, 2, true)] {
                    let (bp2, bf2) = bevel_edges(&p, &f, &seam, w, s, round).unwrap_or_else(|e| panic!("{name} {op:?} w={w} s={s}: {e}"));
                    assert!(closed(&bf2), "{name} {op:?} w={w} s={s}: not closed");
                    assert!(bf2.len() > f.len());
                    assert!((volume(&bp2, &bf2) - volume(&p, &f)).abs() < 0.05, "{name} {op:?} w={w}: volume moved");
                }
            }
        }
    }
}
