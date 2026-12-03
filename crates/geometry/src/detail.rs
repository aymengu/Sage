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

use serde::{Deserialize, Serialize};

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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

/// A detail seen from its own outline: the outline corners, their centre, the outline's
/// area, an "up" direction in the plane, and for every point NOT on the outline its mean value weights over
/// the corners and its height above the blended surface. Paste uses it to place the detail on a face, and
/// the copy finder uses it to ask "is this patch what pasting the detail here would make?".
struct DetailCoords {
    corners: Vec<V3>,
    sc: V3,
    area_s: f32,
    e1: V3,
    inner: Vec<Option<(Vec<f32>, f32)>>,
}

fn detail_coords(detail: &Detail) -> DetailCoords {
    let m = detail.outline.len();
    let corners: Vec<V3> = detail.outline.iter().map(|i| detail.pos[*i]).collect();
    let sc = mul(corners.iter().fold([0.0; 3], |a, c| add(a, *c)), 1.0 / m as f32);
    let area_vec = newell(&corners.iter().map(|c| sub(*c, sc)).collect::<Vec<_>>());
    let ns = unit(area_vec);
    let e1 = reference_dir(ns);
    let e2 = cross(ns, e1);
    let flat: Vec<[f32; 2]> = corners.iter().map(|c| [dot(sub(*c, sc), e1), dot(sub(*c, sc), e2)]).collect();
    let on_outline: HashSet<usize> = detail.outline.iter().copied().collect();
    // (weights, height above the outline's blended surface) for every non-outline point of the detail
    let mut inner: Vec<Option<(Vec<f32>, f32)>> = vec![None; detail.pos.len()];
    for (i, p) in detail.pos.iter().enumerate() {
        if on_outline.contains(&i) {
            continue;
        }
        let w = mean_value(&flat, [dot(sub(*p, sc), e1), dot(sub(*p, sc), e2)]);
        let base = w.iter().zip(&corners).fold([0.0; 3], |a, (wi, c)| add(a, mul(*c, *wi)));
        inner[i] = Some((w, dot(sub(*p, base), ns)));
    }
    DetailCoords { corners, sc, area_s: len(area_vec), e1, inner }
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
        let DetailCoords { corners, sc, area_s, e1, inner, .. } = detail_coords(detail);
        let first = corners.iter().enumerate().map(|(i, c)| (i, dot(unit(sub(*c, sc)), e1))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |x| x.0);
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

/// One face of a `DetailPreview`: its corners in preview space (x right, y DOWN, inside -1..1) and how
/// bright to paint it (0.12 dark .. 1 bright).
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFace {
    pub pts: Vec<[f32; 2]>,
    pub shade: f32,
}

/// A small picture of a copied patch, ready to draw: its faces far to near (painter's order) as seen
/// from above-and-in-front, so a recessed or raised patch reads as such, plus the outline loop.
/// Everything lies inside the square -1..1 and keeps the patch's proportions.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailPreview {
    pub faces: Vec<PreviewFace>,
    pub outline: Vec<[f32; 2]>,
}

/// What a copied patch is, in numbers (for the clipboard's captions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailInfo {
    pub faces: usize,
    /// Corners of the outline: the number of corners a face needs to take this patch.
    pub corners: usize,
    /// Height of the patch's highest / lowest point over its outline's plane, signed (negative = recessed),
    /// as a fraction of the patch's size (square root of its outline's area).
    pub depth: f32,
}

/// A named entry of the clipboard history, as kept between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub name: String,
    pub detail: Detail,
}

/// The clipboard history as JSON text.
pub fn clips_to_json(items: &[ClipItem]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".into())
}

/// The clipboard history from JSON text. Never fails: text that is not a history gives an empty one, and
/// an entry that is broken (indices out of range, non-finite numbers, outline under 3 corners) is dropped.
pub fn clips_from_json(text: &str) -> Vec<ClipItem> {
    serde_json::from_str::<Vec<ClipItem>>(text).map(|v| v.into_iter().filter(|c| c.detail.is_valid()).collect()).unwrap_or_default()
}

/// Most details the clipboard remembers; the oldest is forgotten first.
pub const CLIP_MAX: usize = 40;

/// The clipboard history of Ctrl C: newest first, one entry is the active one (what Ctrl V pastes).
/// Copying a detail that is already there moves it to the front instead of adding a second one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipHistory {
    pub items: Vec<ClipItem>,
    pub active: usize,
}

impl ClipHistory {
    /// Reads a history from JSON text (an empty one when the text is not a history).
    pub fn from_json(text: &str) -> Self {
        let items: Vec<ClipItem> = clips_from_json(text).into_iter().take(CLIP_MAX).collect();
        ClipHistory { items, active: 0 }
    }

    pub fn to_json(&self) -> String {
        clips_to_json(&self.items)
    }

    /// Puts `detail` at the front and makes it the active entry. True when it is a new entry (named
    /// "Detail N", N one more than the highest used), false when the same detail was already kept.
    pub fn push(&mut self, detail: Detail) -> bool {
        self.active = 0;
        if let Some(k) = self.items.iter().position(|c| c.detail == detail) {
            let item = self.items.remove(k);
            self.items.insert(0, item);
            return false;
        }
        let next = self.items.iter().filter_map(|c| c.name.strip_prefix("Detail ")?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
        self.items.insert(0, ClipItem { name: format!("Detail {next}"), detail });
        self.items.truncate(CLIP_MAX);
        true
    }

    /// Makes entry `i` the active one. False when there is no such entry.
    pub fn pick(&mut self, i: usize) -> bool {
        let ok = i < self.items.len();
        if ok {
            self.active = i;
        }
        ok
    }

    /// Forgets entry `i`; the active entry stays the same one where it can.
    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
            if self.active > i {
                self.active -= 1;
            }
            self.active = self.active.min(self.items.len().saturating_sub(1));
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.active = 0;
    }

    /// The active entry, what Ctrl V pastes.
    pub fn current(&self) -> Option<&ClipItem> {
        self.items.get(self.active)
    }
}

impl Detail {
    /// True when every index points at a point, the outline has 3+ corners and every number is finite.
    pub fn is_valid(&self) -> bool {
        let n = self.pos.len();
        self.outline.len() >= 3
            && !self.faces.is_empty()
            && self.outline.iter().all(|v| *v < n)
            && self.faces.iter().all(|f| f.len() >= 3 && f.iter().all(|v| *v < n))
            && self.pos.iter().all(|p| p.iter().all(|x| x.is_finite()))
    }

    /// The patch's own frame: centre of the outline, "right" and "up" in the outline's plane (up = world Z
    /// projected, as paste uses), the normal, and the outline's area.
    fn frame(&self) -> Option<(V3, V3, V3, V3, f32)> {
        if !self.is_valid() {
            return None;
        }
        let corners: Vec<V3> = self.outline.iter().map(|i| self.pos[*i]).collect();
        let sc = mul(corners.iter().fold([0.0; 3], |a, c| add(a, *c)), 1.0 / corners.len() as f32);
        let area_vec = newell(&corners.iter().map(|c| sub(*c, sc)).collect::<Vec<_>>());
        let nrm = unit(area_vec);
        let up = reference_dir(nrm);
        Some((sc, cross(up, nrm), up, nrm, len(area_vec)))
    }

    /// Counts and depth of the patch.
    pub fn info(&self) -> DetailInfo {
        let faces = self.faces.len();
        let corners = self.outline.len();
        let Some((sc, _, _, nrm, area)) = self.frame() else { return DetailInfo { faces, corners, depth: 0.0 } };
        let size = area.sqrt().max(1e-9);
        let (mut hi, mut lo) = (0.0_f32, 0.0_f32);
        for p in &self.pos {
            let h = dot(sub(*p, sc), nrm);
            hi = hi.max(h);
            lo = lo.min(h);
        }
        let depth = if hi >= -lo { hi } else { lo } / size;
        DetailInfo { faces, corners, depth }
    }

    /// The picture of the patch (see `DetailPreview`). Empty when the detail is not valid.
    pub fn preview(&self) -> DetailPreview {
        let Some((sc, ex, up, nrm, area)) = self.frame() else { return DetailPreview { faces: vec![], outline: vec![] } };
        let size = area.sqrt().max(1e-9);
        let (st, ct) = 0.9_f32.sin_cos(); // tilt: looked at from above, leaning toward the viewer
        let light = unit([-0.35, 0.45, 0.82]);
        // (screen x, screen y down, depth toward the viewer) of a point
        let view = |p: V3| -> ([f32; 2], f32) {
            let d = sub(p, sc);
            let (x, u, h) = (dot(d, ex), dot(d, up), dot(d, nrm));
            ([x, -(u * ct + h * st)], h * ct - u * st)
        };
        let scr: Vec<[f32; 2]> = self.pos.iter().map(|p| view(*p).0).collect();
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in &scr {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let half = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 2.0).max(1e-9);
        let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let norm = |q: [f32; 2]| [(q[0] - mid[0]) / half, (q[1] - mid[1]) / half];
        let mut faces: Vec<(f32, PreviewFace)> = Vec::with_capacity(self.faces.len());
        for f in &self.faces {
            let pts3: Vec<V3> = f.iter().map(|v| self.pos[*v]).collect();
            let depth = f.iter().map(|v| view(self.pos[*v]).1).sum::<f32>() / f.len() as f32;
            let nf = unit(newell(&pts3));
            let n_view = [dot(nf, ex), dot(nf, up), dot(nf, nrm)];
            let mean_h = pts3.iter().map(|p| dot(sub(*p, sc), nrm)).sum::<f32>() / pts3.len() as f32;
            // lit from the upper left front; low parts are darker so a recess reads as a recess
            let shade = (0.3 + 0.7 * dot(n_view, light).max(0.0)) * (1.0 + 0.8 * (mean_h / size).clamp(-0.25, 0.25));
            faces.push((depth, PreviewFace { pts: f.iter().map(|v| norm(scr[*v])).collect(), shade: shade.clamp(0.12, 1.0) }));
        }
        faces.sort_by(|a, b| a.0.total_cmp(&b.0));
        DetailPreview { faces: faces.into_iter().map(|x| x.1).collect(), outline: self.outline.iter().map(|v| norm(scr[*v])).collect() }
    }
}

/// How far (as a fraction of the patch's size) a point may be from where pasting the detail would put it
/// for the patch still to count as a copy of the detail. Pieces that were pasted and not touched are exact;
/// a piece that was reshaped by hand is further off and is therefore not "following" the detail any more.
const COPY_TOLERANCE: f32 = 0.06;

/// One place where a detail sits in a mesh: the patch's faces and its outline loop (vertex numbers, in the
/// way the faces are wound).
#[derive(Clone, Debug, PartialEq)]
pub struct DetailCopy {
    pub faces: BTreeSet<usize>,
    pub outline: Vec<usize>,
}

/// Everything the search needs to know about the mesh and the detail, built once.
struct CopyFinder<'a> {
    mesh: &'a EditMesh,
    detail: &'a Detail,
    coords: DetailCoords,
    on_outline: HashSet<usize>,
    /// directed edge -> the detail's face walking it
    d_edge: HashMap<(usize, usize), usize>,
    /// directed edge -> the mesh's face walking it (an edge walked twice the same way is left out: not usable)
    m_edge: HashMap<(usize, usize), usize>,
    vfaces: Vec<Vec<usize>>,
}

/// Binds detail point `dv` to mesh point `mv` (one to one). False when that contradicts an earlier binding.
fn bind(vmap: &mut HashMap<usize, usize>, rev: &mut HashMap<usize, usize>, dv: usize, mv: usize) -> bool {
    match vmap.get(&dv) {
        Some(x) => *x == mv,
        None => {
            if rev.contains_key(&mv) {
                return false;
            }
            vmap.insert(dv, mv);
            rev.insert(mv, dv);
            true
        }
    }
}

impl CopyFinder<'_> {
    /// Lays the detail's seed face on mesh face `g` (turned by `rot` corners) and walks across the detail's
    /// inner edges, matching face after face. `Some` only when the whole detail lands on the mesh with the same
    /// connections, an outline that closes, nothing else attached to its inner points, and the shape of a
    /// paste.
    fn try_at(&self, seed: usize, g: usize, rot: usize) -> Option<DetailCopy> {
        let (d, m) = (self.detail, self.mesh);
        let k = d.faces[seed].len();
        let (mut vmap, mut rev): (HashMap<usize, usize>, HashMap<usize, usize>) = (HashMap::new(), HashMap::new());
        for i in 0..k {
            if !bind(&mut vmap, &mut rev, d.faces[seed][i], m.faces[g][(i + rot) % k]) {
                return None;
            }
        }
        let mut fmap: Vec<Option<usize>> = vec![None; d.faces.len()];
        fmap[seed] = Some(g);
        let mut stack = vec![seed];
        while let Some(fa) = stack.pop() {
            let f = &d.faces[fa];
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                let Some(&fb) = self.d_edge.get(&(b, a)) else { continue }; // an outline edge: no face of the detail beyond it
                let (ma, mb) = (*vmap.get(&a)?, *vmap.get(&b)?);
                let gb = *self.m_edge.get(&(mb, ma))?;
                if let Some(done) = fmap[fb] {
                    if done != gb {
                        return None;
                    }
                    continue;
                }
                let (fv, gv) = (&d.faces[fb], &m.faces[gb]);
                if fv.len() != gv.len() {
                    return None;
                }
                let n = fv.len();
                let j = (0..n).find(|j| fv[*j] == b && fv[(*j + 1) % n] == a)?;
                let t = (0..n).find(|t| gv[*t] == mb && gv[(*t + 1) % n] == ma)?;
                for q in 0..n {
                    if !bind(&mut vmap, &mut rev, fv[(j + q) % n], gv[(t + q) % n]) {
                        return None;
                    }
                }
                fmap[fb] = Some(gb);
                stack.push(fb);
            }
        }
        let faces: BTreeSet<usize> = fmap.iter().copied().collect::<Option<Vec<usize>>>()?.into_iter().collect();
        if faces.len() != d.faces.len() || vmap.len() != d.pos.len() {
            return None;
        }
        // the outline of what was matched is the detail's outline, in the same order
        let lp = outline_loop(m, &faces).ok()?;
        let mapped: Vec<usize> = d.outline.iter().map(|v| vmap.get(v).copied()).collect::<Option<_>>()?;
        let start = lp.iter().position(|v| *v == mapped[0])?;
        if lp.len() != mapped.len() || (0..lp.len()).any(|i| lp[(start + i) % lp.len()] != mapped[i]) {
            return None;
        }
        // nothing else hangs on the inner points: they belong to this patch alone
        for (dv, mv) in &vmap {
            if !self.on_outline.contains(dv) && self.vfaces[*mv].iter().any(|f| !faces.contains(f)) {
                return None;
            }
        }
        // the shape: every inner point sits where pasting the detail on this outline would put it
        let corners: Vec<V3> = mapped.iter().map(|v| m.pos[*v]).collect();
        let tc = mul(corners.iter().fold([0.0; 3], |a, c| add(a, *c)), 1.0 / corners.len() as f32);
        let area_vec = newell(&corners.iter().map(|c| sub(*c, tc)).collect::<Vec<_>>());
        let (nt, area_t) = (unit(area_vec), len(area_vec));
        if area_t < 1e-12 {
            return None;
        }
        let scale = if self.coords.area_s > 1e-12 { (area_t / self.coords.area_s).sqrt() } else { 1.0 };
        let size = area_t.sqrt();
        for (i, slot) in self.coords.inner.iter().enumerate() {
            if let Some((w, h)) = slot {
                let base = w.iter().zip(&corners).fold([0.0; 3], |a, (wi, c)| add(a, mul(*c, *wi)));
                let want = add(base, mul(nt, h * scale));
                if len(sub(want, m.pos[vmap[&i]])) > COPY_TOLERANCE * size {
                    return None;
                }
            }
        }
        Some(DetailCopy { faces, outline: lp })
    }
}

impl EditMesh {
    /// Every place in the mesh where `detail` sits: patches that are connected like the detail, have its
    /// outline, and whose inner points are where pasting the detail on that outline puts them (so a piece
    /// that was pasted and left alone is found, a piece that was reshaped by hand is not). Position, size,
    /// outline shape and rotation do not matter. The copies never share a face.
    pub fn find_detail_copies(&self, detail: &Detail) -> Vec<DetailCopy> {
        if !detail.is_valid() {
            return vec![];
        }
        let n = self.pos.len();
        let on_outline: HashSet<usize> = detail.outline.iter().copied().collect();
        let Some(seed) = (0..detail.faces.len()).max_by_key(|i| detail.faces[*i].iter().filter(|v| !on_outline.contains(v)).count()) else { return vec![] };
        let mut m_edge: HashMap<(usize, usize), usize> = HashMap::new();
        let mut twice: HashSet<(usize, usize)> = HashSet::new();
        let mut vfaces: Vec<Vec<usize>> = vec![vec![]; n];
        for (fi, f) in self.faces.iter().enumerate() {
            if f.len() < 3 || f.iter().any(|v| *v >= n) {
                continue;
            }
            for k in 0..f.len() {
                let e = (f[k], f[(k + 1) % f.len()]);
                if m_edge.insert(e, fi).is_some() {
                    twice.insert(e);
                }
                vfaces[f[k]].push(fi);
            }
        }
        for e in twice {
            m_edge.remove(&e);
        }
        let mut d_edge: HashMap<(usize, usize), usize> = HashMap::new();
        for (fi, f) in detail.faces.iter().enumerate() {
            for k in 0..f.len() {
                d_edge.insert((f[k], f[(k + 1) % f.len()]), fi);
            }
        }
        let finder = CopyFinder { mesh: self, detail, coords: detail_coords(detail), on_outline, d_edge, m_edge, vfaces };
        let k = detail.faces[seed].len();
        let mut taken: HashSet<usize> = HashSet::new();
        let mut out: Vec<DetailCopy> = Vec::new();
        for (gi, g) in self.faces.iter().enumerate() {
            if g.len() != k || g.iter().any(|v| *v >= n) || taken.contains(&gi) {
                continue;
            }
            for rot in 0..k {
                if let Some(c) = finder.try_at(seed, gi, rot) {
                    if c.faces.iter().all(|f| !taken.contains(f)) {
                        taken.extend(c.faces.iter().copied());
                        out.push(c);
                    }
                    break;
                }
            }
        }
        out
    }

    /// Replaces each of `copies` (from `find_detail_copies`, on this same mesh) by `with`, welded to the
    /// copy's own outline: the old inside is dropped and `with` is pasted on the outline the way Ctrl V would.
    /// Returns the new faces and how many copies were skipped (their outline has another number of corners
    /// than `with`). `Err` when none could be replaced; the mesh is unchanged on `Err`.
    pub fn replace_detail_copies(&mut self, copies: &[DetailCopy], with: &Detail) -> Result<(Vec<usize>, usize), String> {
        let m = with.outline.len();
        let usable: Vec<&DetailCopy> = copies.iter().filter(|c| c.outline.len() == m).collect();
        let skipped = copies.len() - usable.len();
        if usable.is_empty() {
            return Err(match copies.first() {
                None => "Replace: no copies to replace".into(),
                Some(c) => format!("Replace: the new shape has {m} corners, the copies have {}; copy the whole panel with its border", c.outline.len()),
            });
        }
        let backup = self.clone();
        let removed: HashSet<usize> = usable.iter().flat_map(|c| c.faces.iter().copied()).collect();
        let mut faces: Vec<Vec<usize>> = self.faces.iter().enumerate().filter(|(i, _)| !removed.contains(i)).map(|(_, f)| f.clone()).collect();
        let mut targets: BTreeSet<usize> = BTreeSet::new();
        for c in &usable {
            targets.insert(faces.len());
            faces.push(c.outline.clone()); // the old inside becomes one plain face again
        }
        self.faces = faces;
        match self.paste_detail(with, &targets) {
            Ok((ids, _)) => {
                self.compact(&[]); // the old inside's points are used by nothing now
                Ok((ids, skipped))
            }
            Err(e) => {
                *self = backup;
                Err(e)
            }
        }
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
        recessed_with(0.85, 0.3)
    }

    /// `recessed` with the depth (the extruded floor is scaled by `sink`) and the inset size chosen.
    fn recessed_with(sink: f32, inset: f32) -> (EditMesh, BTreeSet<usize>, usize) {
        let mut m = quad_sphere(1.0, 2);
        let (v0, f_count) = (m.pos.len(), m.faces.len());
        let f = (0..f_count)
            .max_by(|a, b| {
                let z = |i: usize| m.faces[i].iter().map(|v| m.pos[*v][2]).sum::<f32>();
                z(*a).total_cmp(&z(*b))
            })
            .unwrap();
        let pick = |m: &EditMesh| Selection::from_faces(m, &BTreeSet::from([f]));
        m.inset(&pick(&m), inset).unwrap();
        let new = m.extrude(&pick(&m)).unwrap();
        for v in new {
            m.pos[v] = mul(m.pos[v], sink);
        }
        m.inset(&pick(&m), inset).unwrap();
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

    #[test]
    fn the_preview_fits_the_unit_square_and_draws_every_face() {
        let (m, patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        let pv = d.preview();
        assert_eq!(pv.faces.len(), patch.len());
        assert_eq!(pv.outline.len(), 4);
        let all = pv.faces.iter().flat_map(|f| f.pts.iter()).chain(pv.outline.iter());
        let mut widest = 0.0_f32;
        for q in all {
            assert!(q[0].abs() <= 1.0001 && q[1].abs() <= 1.0001, "outside the square: {q:?}");
            widest = widest.max(q[0].abs()).max(q[1].abs());
        }
        assert!(widest > 0.99, "the picture should fill its square");
        assert!(pv.faces.iter().all(|f| (0.12..=1.0).contains(&f.shade)));
        assert_eq!(pv, d.preview(), "same detail, same picture");
    }

    #[test]
    fn the_info_counts_and_tells_a_recess() {
        let (m, patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        let i = d.info();
        assert_eq!((i.faces, i.corners), (patch.len(), 4));
        assert!(i.depth < -0.01, "an extruded-in panel is recessed: {}", i.depth);
    }

    #[test]
    fn the_history_survives_json_and_drops_broken_entries() {
        let (m, patch, _) = recessed();
        let good = ClipItem { name: "Detail 1".into(), detail: m.copy_detail(&patch).unwrap() };
        let mut bad = good.clone();
        bad.name = "broken".into();
        bad.detail.faces[0][0] = 9999;
        let text = clips_to_json(&[good.clone(), bad]);
        assert_eq!(clips_from_json(&text), vec![good]);
        assert!(clips_from_json("not json").is_empty());
        assert!(clips_from_json("").is_empty());
    }

    #[test]
    fn the_history_keeps_newest_first_and_does_not_duplicate() {
        let (m, patch, _) = recessed();
        let a = m.copy_detail(&patch).unwrap();
        let mut b = a.clone();
        b.pos[0][2] += 0.01;
        let mut h = ClipHistory::default();
        assert!(h.current().is_none());
        assert!(h.push(a.clone()));
        assert!(h.push(b.clone()));
        assert_eq!(h.items.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Detail 2", "Detail 1"]);
        assert_eq!(h.current().unwrap().detail, b);
        // copying `a` again moves it to the front, same name, still two entries
        assert!(!h.push(a.clone()));
        assert_eq!(h.items.len(), 2);
        assert_eq!((h.items[0].name.as_str(), &h.items[0].detail), ("Detail 1", &a));
        assert_eq!(h.active, 0);
    }

    #[test]
    fn picking_and_removing_keep_the_active_entry_sensible() {
        let (m, patch, _) = recessed();
        let base = m.copy_detail(&patch).unwrap();
        let mut h = ClipHistory::default();
        for k in 0..4 {
            let mut d = base.clone();
            d.pos[0][2] += k as f32 * 0.01;
            h.push(d);
        }
        assert_eq!(h.items.len(), 4);
        assert!(h.pick(2));
        assert!(!h.pick(9));
        assert_eq!(h.active, 2);
        let kept = h.current().unwrap().name.clone();
        h.remove(0); // an older-than-active removal shifts the index but not the entry
        assert_eq!(h.current().unwrap().name, kept);
        h.remove(h.active); // removing the active one leaves a valid active entry
        assert!(h.current().is_some());
        h.clear();
        assert!(h.items.is_empty() && h.current().is_none());
        h.remove(3); // nothing to remove is fine
    }

    #[test]
    fn the_history_forgets_its_oldest_entries_past_the_limit() {
        let (m, patch, _) = recessed();
        let base = m.copy_detail(&patch).unwrap();
        let mut h = ClipHistory::default();
        for k in 0..(CLIP_MAX + 5) {
            let mut d = base.clone();
            d.pos[0][2] += k as f32 * 0.001;
            h.push(d);
        }
        assert_eq!(h.items.len(), CLIP_MAX);
        assert_eq!(h.items[0].name, format!("Detail {}", CLIP_MAX + 5));
        let back = ClipHistory::from_json(&h.to_json());
        assert_eq!(back.items, h.items);
    }

    /// The recessed patch plus pasted copies of it on three faces far from it and from each other (highest x,
    /// lowest x, lowest z). Returns the mesh, the detail, the original's faces and each copy's faces.
    fn scattered() -> (EditMesh, Detail, BTreeSet<usize>, Vec<BTreeSet<usize>>) {
        let (mut m, mut patch, _) = recessed();
        let d = m.copy_detail(&patch).unwrap();
        let cz = |m: &EditMesh, i: usize| {
            let f = &m.faces[i];
            mul(f.iter().fold([0.0; 3], |a, v| add(a, m.pos[*v])), 1.0 / f.len() as f32)
        };
        let mut copies = vec![];
        for axis in [(0usize, 1.0_f32), (0, -1.0), (2, -1.0)] {
            let g = (0..m.faces.len())
                .filter(|i| !patch.contains(i) && copies.iter().all(|c: &BTreeSet<usize>| !c.contains(i)) && m.faces[*i].len() == 4)
                .max_by(|a, b| (axis.1 * cz(&m, *a)[axis.0]).total_cmp(&(axis.1 * cz(&m, *b)[axis.0])))
                .unwrap();
            let (ids, _) = m.paste_detail(&d, &BTreeSet::from([g])).unwrap();
            // pasting renumbers faces: earlier copies keep their ids only because paste removes the target and appends
            let shift = |c: BTreeSet<usize>| -> BTreeSet<usize> { c.into_iter().map(|f| if f > g { f - 1 } else { f }).collect() };
            copies = copies.into_iter().map(shift).collect();
            patch = shift(patch);
            copies.push(ids.into_iter().collect());
        }
        (m, d, patch, copies)
    }

    #[test]
    fn every_pasted_copy_and_the_original_are_found() {
        let (m, d, _, copies) = scattered();
        let found = m.find_detail_copies(&d);
        assert_eq!(found.len(), 4, "the original and three pasted copies");
        for c in &copies {
            assert!(found.iter().any(|f| &f.faces == c), "a pasted copy was not found");
        }
        assert!(found.iter().all(|f| f.faces.len() == d.faces.len() && f.outline.len() == 4));
    }

    #[test]
    fn a_plain_mesh_has_no_copies_and_a_reshaped_piece_is_not_one() {
        let plain = quad_sphere(1.0, 2);
        let (mut m, d2, _, copies2) = scattered();
        assert!(plain.find_detail_copies(&d2).is_empty(), "a plain grid is not a recessed panel");
        // push one pasted copy's floor point out: it no longer follows the detail
        let inner_vertex = {
            let outline: HashSet<usize> = outline_loop(&m, &copies2[1]).unwrap().into_iter().collect();
            copies2[1].iter().flat_map(|f| m.faces[*f].clone()).find(|v| !outline.contains(v)).unwrap()
        };
        let n = unit(m.pos[inner_vertex]);
        m.pos[inner_vertex] = add(m.pos[inner_vertex], mul(n, 0.4));
        let found = m.find_detail_copies(&d2);
        assert_eq!(found.len(), 3);
        assert!(found.iter().all(|f| f.faces != copies2[1]));
    }

    #[test]
    fn replacing_the_chosen_copies_leaves_the_others_alone() {
        let (mut m, old, patch, copies) = scattered();
        let (other, other_patch, _) = recessed_with(0.6, 0.35);
        let new = other.copy_detail(&other_patch).unwrap();
        let found = m.find_detail_copies(&old);
        // follow: every copy except the second pasted one and the original
        let follow: Vec<DetailCopy> = found.iter().filter(|c| c.faces != copies[1] && c.faces != patch).cloned().collect();
        assert_eq!(follow.len(), 2);
        let (ids, skipped) = m.replace_detail_copies(&follow, &new).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(ids.len(), 2 * new.faces.len());
        closed_and_wound(&m);
        let used: HashSet<usize> = m.faces.iter().flatten().copied().collect();
        assert_eq!(used.len(), m.pos.len(), "the replaced pieces' old points are gone");
        assert!(m.pos.iter().all(|p| p.iter().all(|x| x.is_finite())));
        assert_eq!(m.find_detail_copies(&old).len(), 2, "the original and the one left out still have the old shape");
        assert_eq!(m.find_detail_copies(&new).len(), 2, "the two replaced pieces have the new shape");
    }

    #[test]
    fn replacing_with_another_corner_count_changes_nothing() {
        let (mut m, old, _, _) = scattered();
        let found = m.find_detail_copies(&old);
        let mut three = old.clone();
        three.outline.pop();
        let before = m.clone();
        let e = m.replace_detail_copies(&found, &three).unwrap_err();
        assert!(e.contains("corners"), "{e}");
        assert_eq!(m, before);
        assert!(m.replace_detail_copies(&[], &old).is_err());
    }
}
