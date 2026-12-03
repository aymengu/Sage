//! Two tools that treat a patch of selected faces as ONE face. Headless and tested.
//!
//! * `EditMesh::region_slide_plan`: Edge Slide of a whole patch. The patch's outline slides exactly like
//!   the edges of a single selected face would; the points inside it are carried along (inverse-distance
//!   blend of the outline's slide vectors), so the patch moves as one piece.
//! * `EditMesh::copy_detail` / `paste_detail`: Ctrl C / Ctrl V of a patch (an inset, an extruded-in panel,
//!   anything with ONE outline). Paste puts the patch on every target face: the patch's outline corners
//!   become the target face's corners (so the mesh stays closed and welded to its neighbours), the inside is
//!   carried over with mean value coordinates (so it adapts to any size and shape of the target) and its
//!   height follows the target's normal, scaled by the size ratio.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::edit_ops::{EditMesh, SlideVert};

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
fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-20 { mul(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

/// A copied patch: its points, its faces (indices into `pos`) and its outline, in winding order.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub pos: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    /// Indices into `pos`: the corners of the patch's one outline, walked the way the faces are wound.
    pub outline: Vec<usize>,
}

/// The directed outline edges of a patch (walked by one patch face, the other way by none), as a map
/// corner -> next corner. `Err` unless there is exactly one simple loop.
fn outline_loop(m: &EditMesh, faces: &BTreeSet<usize>) -> Result<Vec<usize>, String> {
    let n = m.pos.len();
    let mut dir: HashSet<(usize, usize)> = HashSet::new();
    for fi in faces {
        let Some(f) = m.faces.get(*fi).filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) else { continue };
        for k in 0..f.len() {
            dir.insert((f[k], f[(k + 1) % f.len()]));
        }
    }
    if dir.is_empty() {
        return Err("select some faces first".into());
    }
    let mut next: HashMap<usize, usize> = HashMap::new();
    for &(a, b) in &dir {
        if !dir.contains(&(b, a)) && next.insert(a, b).is_some() {
            return Err("the selected faces pinch together at a point; select one clean patch".into());
        }
    }
    let Some(&start) = next.keys().min() else { return Err("the selected faces have no outline (a closed surface)".into()) };
    let mut lp = vec![start];
    let mut cur = start;
    while let Some(&nx) = next.get(&cur) {
        if nx == start {
            break;
        }
        if lp.contains(&nx) {
            return Err("the selected faces do not form one clean patch".into());
        }
        lp.push(nx);
        cur = nx;
    }
    if lp.len() != next.len() {
        return Err("the selected faces have more than one outline (a hole or two patches)".into());
    }
    if lp.len() < 3 {
        return Err("the selected faces have no outline".into());
    }
    Ok(lp)
}

/// Area vector (Newell) of a closed loop of points: its direction is the normal, half its length the area.
fn newell(pts: &[V3]) -> V3 {
    let mut s = [0.0_f32; 3];
    for k in 0..pts.len() {
        s = add(s, cross(pts[k], pts[(k + 1) % pts.len()]));
    }
    mul(s, 0.5)
}

/// A direction in the plane of normal `nrm` that every copy and paste agrees on: world +Z (or +X when the
/// normal is close to it) projected into the plane.
fn reference_dir(nrm: V3) -> V3 {
    let w = if nrm[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    unit(sub(w, mul(nrm, dot(w, nrm))))
}

/// Mean value coordinates of the 2D point `x` in the polygon `poly` (works for concave outlines too).
fn mean_value(poly: &[[f32; 2]], x: [f32; 2]) -> Vec<f32> {
    let n = poly.len();
    let d: Vec<[f32; 2]> = poly.iter().map(|p| [p[0] - x[0], p[1] - x[1]]).collect();
    let r: Vec<f32> = d.iter().map(|v| v[0].hypot(v[1])).collect();
    let eps = 1e-6;
    for i in 0..n {
        if r[i] < eps {
            let mut w = vec![0.0; n];
            w[i] = 1.0;
            return w;
        }
    }
    let mut ang = vec![0.0_f32; n];
    let mut tn = vec![0.0_f32; n];
    for i in 0..n {
        let j = (i + 1) % n;
        let c = d[i][0] * d[j][1] - d[i][1] * d[j][0];
        let dt = d[i][0] * d[j][0] + d[i][1] * d[j][1];
        if c.abs() < eps * r[i] * r[j] && dt < 0.0 {
            // on the edge i -> j: plain linear weights
            let mut w = vec![0.0; n];
            w[i] = r[j] / (r[i] + r[j]);
            w[j] = r[i] / (r[i] + r[j]);
            return w;
        }
        ang[i] = c.atan2(dt);
        tn[i] = (ang[i] / 2.0).tan();
    }
    let mut w: Vec<f32> = (0..n).map(|i| (tn[(i + n - 1) % n] + tn[i]) / r[i]).collect();
    let s: f32 = w.iter().sum();
    if !s.is_finite() || s.abs() < 1e-12 {
        return vec![1.0 / n as f32; n];
    }
    for v in &mut w {
        *v /= s;
    }
    w
}

impl EditMesh {
    /// Edge Slide of a whole patch of faces as if it were one face: the patch's outline is slid like a
    /// selected face's edges (`edge_slide_plan`), every point inside the patch gets the inverse-distance blend
    /// of the outline's slide vectors. `Err` when the patch has no single clean outline or Edge Slide
    /// refuses it.
    pub fn region_slide_plan(&self, faces: &BTreeSet<usize>) -> Result<Vec<SlideVert>, String> {
        let lp = outline_loop(self, faces).map_err(|e| format!("Edge Slide: {e}"))?;
        let edges: Vec<(usize, usize)> = (0..lp.len()).map(|k| (lp[k].min(lp[(k + 1) % lp.len()]), lp[k].max(lp[(k + 1) % lp.len()]))).collect();
        let mut plan = self.edge_slide_plan(&edges)?;
        let on_outline: HashSet<usize> = lp.iter().copied().collect();
        let mut inside: BTreeSet<usize> = BTreeSet::new();
        for fi in faces {
            if let Some(f) = self.faces.get(*fi) {
                inside.extend(f.iter().copied().filter(|v| !on_outline.contains(v) && *v < self.pos.len()));
            }
        }
        let rim: Vec<SlideVert> = plan.clone();
        for v in inside {
            let p = self.pos[v];
            let (mut neg, mut pos, mut total) = ([0.0_f32; 3], [0.0_f32; 3], 0.0_f32);
            let mut nearest = (f32::MAX, 0usize);
            for sv in &rim {
                let d = sub(self.pos[sv.v], p);
                let d2 = dot(d, d);
                if d2 < nearest.0 {
                    nearest = (d2, sv.chain);
                }
                let w = 1.0 / (d2 + 1e-9);
                neg = add(neg, mul(sv.neg, w));
                pos = add(pos, mul(sv.pos, w));
                total += w;
            }
            if total > 0.0 {
                plan.push(SlideVert { v, neg: mul(neg, 1.0 / total), pos: mul(pos, 1.0 / total), chain: nearest.1 });
            }
        }
        Ok(plan)
    }

    /// Ctrl C: copies the patch of `faces` (one connected patch with a single outline).
    pub fn copy_detail(&self, faces: &BTreeSet<usize>) -> Result<Detail, String> {
        let outline = outline_loop(self, faces).map_err(|e| format!("Copy: {e}"))?;
        let n = self.pos.len();
        let mut local: HashMap<usize, usize> = HashMap::new();
        let mut pos: Vec<V3> = Vec::new();
        let mut take = |v: usize, pos: &mut Vec<V3>| *local.entry(v).or_insert_with(|| {
            pos.push(self.pos[v]);
            pos.len() - 1
        });
        let outline_local: Vec<usize> = outline.iter().map(|v| take(*v, &mut pos)).collect();
        let mut out_faces = Vec::new();
        for fi in faces {
            let Some(f) = self.faces.get(*fi).filter(|f| f.len() >= 3 && f.iter().all(|v| *v < n)) else { continue };
            out_faces.push(f.iter().map(|v| take(*v, &mut pos)).collect());
        }
        Ok(Detail { pos, faces: out_faces, outline: outline_local })
    }

    /// Ctrl V: puts `detail` on every face of `targets` that has as many corners as the detail's outline.
    /// Each such face is replaced by the detail's faces, welded to the face's own corners. Returns the new
    /// faces' indices and how many target faces were skipped (a different corner count). `Err` when none
    /// could take it. The mesh is unchanged on `Err`.
    pub fn paste_detail(&mut self, detail: &Detail, targets: &BTreeSet<usize>) -> Result<(Vec<usize>, usize), String> {
        let m = detail.outline.len();
        let n = self.pos.len();
        if m < 3 || detail.outline.iter().any(|v| *v >= detail.pos.len()) {
            return Err("Paste: the copied detail is empty".into());
        }
        let usable: Vec<usize> = targets.iter().copied().filter(|fi| self.faces.get(*fi).is_some_and(|f| f.len() == m && f.iter().all(|v| *v < n))).collect();
        let skipped = targets.len() - usable.len();
        if usable.is_empty() {
            return Err(if targets.is_empty() { "Paste: select the faces to paste onto".into() } else { format!("Paste: the copied detail has {m} corners, the selected faces have another number") });
        }
        // The detail in its own frame: outline corners, plane, and every point's mean value coordinates.
        let corners: Vec<V3> = detail.outline.iter().map(|i| detail.pos[*i]).collect();
        let sc = mul(corners.iter().fold([0.0; 3], |a, c| add(a, *c)), 1.0 / m as f32);
        let area_vec = newell(&corners.iter().map(|c| sub(*c, sc)).collect::<Vec<_>>());
        let ns = unit(area_vec);
        let area_s = len(area_vec);
        let e1 = reference_dir(ns);
        let e2 = cross(ns, e1);
        let flat: Vec<[f32; 2]> = corners.iter().map(|c| [dot(sub(*c, sc), e1), dot(sub(*c, sc), e2)]).collect();
        let on_outline: HashMap<usize, usize> = detail.outline.iter().enumerate().map(|(k, v)| (*v, k)).collect();
        let first = corners.iter().enumerate().map(|(i, c)| (i, dot(unit(sub(*c, sc)), e1))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |x| x.0);
        // (weights, height above the outline's blended surface) for every non-outline point of the detail
        let mut inner: Vec<Option<(Vec<f32>, f32)>> = vec![None; detail.pos.len()];
        for (i, p) in detail.pos.iter().enumerate() {
            if on_outline.contains_key(&i) {
                continue;
            }
            let w = mean_value(&flat, [dot(sub(*p, sc), e1), dot(sub(*p, sc), e2)]);
            let base = w.iter().zip(&corners).fold([0.0; 3], |a, (wi, c)| add(a, mul(*c, *wi)));
            inner[i] = Some((w, dot(sub(*p, base), ns)));
        }
        let mut faces: Vec<Vec<usize>> = Vec::with_capacity(self.faces.len());
        let target_set: HashSet<usize> = usable.iter().copied().collect();
        for (fi, f) in self.faces.iter().enumerate() {
            if !target_set.contains(&fi) {
                faces.push(f.clone());
            }
        }
        let mut pos = self.pos.clone();
        let mut new_faces: Vec<Vec<usize>> = Vec::new();
        for fi in &usable {
            let tf = self.faces[*fi].clone();
            let tp: Vec<V3> = tf.iter().map(|v| self.pos[*v]).collect();
            let tc = mul(tp.iter().fold([0.0; 3], |a, c| add(a, *c)), 1.0 / m as f32);
            let area_vec_t = newell(&tp.iter().map(|c| sub(*c, tc)).collect::<Vec<_>>());
            let nt = unit(area_vec_t);
            let f1 = reference_dir(nt);
            let tfirst = tp.iter().enumerate().map(|(i, c)| (i, dot(unit(sub(*c, tc)), f1))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |x| x.0);
            let shift = (tfirst + m - first) % m; // source corner i lands on target corner (i + shift) % m
            let scale = if area_s > 1e-12 { (len(area_vec_t) / area_s).sqrt() } else { 1.0 };
            let mut map: Vec<usize> = vec![usize::MAX; detail.pos.len()];
            for (k, v) in detail.outline.iter().enumerate() {
                map[*v] = tf[(k + shift) % m];
            }
            for (i, slot) in inner.iter().enumerate() {
                if let Some((w, h)) = slot {
                    let base = w.iter().enumerate().fold([0.0; 3], |a, (k, wi)| add(a, mul(tp[(k + shift) % m], *wi)));
                    pos.push(add(base, mul(nt, h * scale)));
                    map[i] = pos.len() - 1;
                }
            }
            for f in &detail.faces {
                new_faces.push(f.iter().map(|v| map[*v]).collect());
            }
        }
        let first_new = faces.len();
        faces.extend(new_faces);
        let ids: Vec<usize> = (first_new..faces.len()).collect();
        self.pos = pos;
        self.faces = faces;
        Ok((ids, skipped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad_sphere::quad_sphere;
    use crate::select::Selection;

    /// The user's detail: a sphere face, inset, extruded inward, inset again. Returns the mesh, the patch
    /// (every face the three steps made, the ring on the sphere included) and the original face.
    fn recessed() -> (EditMesh, BTreeSet<usize>, usize) {
        let mut m = quad_sphere(1.0, 2);
        let (v0, f_count) = (m.pos.len(), m.faces.len());
        let f = (0..f_count)
            .max_by(|a, b| {
                let z = |i: usize| m.faces[i].iter().map(|v| m.pos[*v][2]).sum::<f32>();
                z(*a).total_cmp(&z(*b))
            })
            .unwrap();
        let pick = |m: &EditMesh| Selection::from_faces(m, &BTreeSet::from([f]));
        m.inset(&pick(&m), 0.3).unwrap();
        let new = m.extrude(&pick(&m)).unwrap();
        for v in new {
            m.pos[v] = mul(m.pos[v], 0.85);
        }
        m.inset(&pick(&m), 0.3).unwrap();
        let patch: BTreeSet<usize> = (0..m.faces.len()).filter(|i| *i == f || m.faces[*i].iter().any(|v| *v >= v0)).collect();
        (m, patch, f)
    }

    fn closed_and_wound(m: &EditMesh) {
        let mut dir: HashSet<(usize, usize)> = HashSet::new();
        for f in &m.faces {
            for k in 0..f.len() {
                assert!(dir.insert((f[k], f[(k + 1) % f.len()])), "an edge is walked twice the same way");
            }
        }
        assert!(dir.iter().all(|(a, b)| dir.contains(&(*b, *a))), "closed and consistently wound");
        let used: HashSet<usize> = m.faces.iter().flatten().copied().collect();
        assert_eq!(used.len() as i64 - (dir.len() / 2) as i64 + m.faces.len() as i64, 2, "Euler 2");
    }

    #[test]
    fn the_patch_has_one_outline_of_four_corners() {
        let (m, patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        assert_eq!(d.outline.len(), 4);
        assert_eq!(d.faces.len(), patch.len());
    }

    #[test]
    fn two_separate_patches_are_refused() {
        let m = quad_sphere(1.0, 2);
        let e = m.copy_detail(&BTreeSet::from([0, 40])).unwrap_err();
        assert!(e.contains("outline") || e.contains("patch"), "{e}");
    }

    #[test]
    fn paste_keeps_the_mesh_closed_and_follows_the_target_normal() {
        let (mut m, patch, f) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        // a target face far from the patch (lowest z) that is not part of it
        let g = (0..m.faces.len())
            .filter(|i| !patch.contains(i))
            .min_by(|a, b| {
                let z = |i: usize| m.faces[i].iter().map(|v| m.pos[*v][2]).sum::<f32>();
                z(*a).total_cmp(&z(*b))
            })
            .unwrap();
        let tp: Vec<V3> = m.faces[g].iter().map(|v| m.pos[*v]).collect();
        let tc = mul(tp.iter().fold([0.0; 3], |a, c| add(a, *c)), 0.25);
        let (faces_before, verts_before) = (m.faces.len(), m.pos.len());
        let (ids, skipped) = m.paste_detail(&d, &BTreeSet::from([g])).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(ids.len(), patch.len());
        assert_eq!(m.faces.len(), faces_before - 1 + patch.len());
        assert_eq!(m.pos.len(), verts_before + d.pos.len() - 4);
        closed_and_wound(&m);
        // the pasted floor sits under the target's middle, on the same side of the sphere
        let floor = m.pos.len() - 1; // the last point the paste made is a point of the detail's inside
        let (a, b) = (unit(m.pos[floor]), unit(tc));
        assert!(dot(a, b) > 0.95, "pasted detail is not on the target face: {}", dot(a, b));
        assert!(len(m.pos[floor]) < len(tc) + 1e-4, "it should be recessed, not raised");
        let _ = f;
    }

    #[test]
    fn paste_adapts_to_a_smaller_and_a_skewed_face() {
        let (mut m, patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        let g = (0..m.faces.len()).filter(|i| !patch.contains(i)).next().unwrap();
        // squash and skew the target face's corners
        let tf = m.faces[g].clone();
        let c = mul(tf.iter().fold([0.0; 3], |a, v| add(a, m.pos[*v])), 0.25);
        for (k, v) in tf.iter().enumerate() {
            let p = m.pos[*v];
            m.pos[*v] = add(c, mul(sub(p, c), if k == 0 { 0.4 } else { 0.7 }));
        }
        let (ids, _) = m.paste_detail(&d, &BTreeSet::from([g])).unwrap();
        for p in &m.pos {
            assert!(p.iter().all(|x| x.is_finite()));
        }
        closed_and_wound(&m);
        // every pasted face keeps a positive area (nothing folded inside out) seen along the target normal
        for i in ids {
            let f = &m.faces[i];
            let pts: Vec<V3> = f.iter().map(|v| m.pos[*v]).collect();
            assert!(len(newell(&pts)) > 1e-6, "a pasted face collapsed");
        }
    }

    #[test]
    fn paste_on_a_face_with_another_corner_count_is_refused_and_changes_nothing() {
        let (m, patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        let mut tri = EditMesh::new(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], vec![vec![0, 2, 1], vec![0, 1, 3], vec![1, 2, 3], vec![2, 0, 3]]);
        let before = tri.clone();
        let e = tri.paste_detail(&d, &BTreeSet::from([0])).unwrap_err();
        assert!(e.contains("corners"), "{e}");
        assert_eq!(tri, before);
    }

    #[test]
    fn a_whole_patch_slides_as_one_face() {
        let (m, patch, _) = recessed();
        let plan = m.region_slide_plan(&patch).expect("a clean patch can slide");
        // every point of the patch is in the plan once
        let mut verts: Vec<usize> = patch.iter().flat_map(|f| m.faces[*f].clone()).collect();
        verts.sort_unstable();
        verts.dedup();
        let mut planned: Vec<usize> = plan.iter().map(|s| s.v).collect();
        planned.sort_unstable();
        assert_eq!(planned, verts);
        let mut moved = m.clone();
        moved.apply_edge_slide(&plan, 0.5);
        assert_eq!(moved.faces, m.faces);
        let travelled = plan.iter().filter(|s| len(sub(moved.pos[s.v], m.pos[s.v])) > 1e-5).count();
        assert!(travelled * 10 > plan.len() * 8, "the patch's inside is carried along with its outline");
        assert!(moved.pos.iter().all(|p| p.iter().all(|x| x.is_finite())));
    }
}
