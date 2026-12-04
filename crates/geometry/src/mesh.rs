use crate::attribute::{AttrData, AttributeSet};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Name of the mandatory point attribute holding vertex positions.
pub const POSITION: &str = "position";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    FaceTooSmall { face: usize },
    IndexOutOfRange { face: usize, index: u32, points: usize },
    /// Stored data that does not fit together (a file that was damaged or edited by hand): the
    /// offsets, attribute lengths or creases disagree. The text says which.
    Inconsistent(String),
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FaceTooSmall { face } => write!(f, "face {face} has fewer than 3 corners"),
            Self::IndexOutOfRange { face, index, points } => {
                write!(f, "face {face} references point {index}, mesh has {points}")
            }
            Self::Inconsistent(why) => write!(f, "inconsistent mesh data: {why}"),
        }
    }
}
impl std::error::Error for MeshError {}

/// Polygon mesh in a compact, GPU-friendly layout (flat arrays, no pointers).
///
/// * `points`  - attribute domain with one element per vertex (`position`, `mask`, ...)
/// * `faces`   - attribute domain with one element per polygon (`material_index`, ...)
/// * topology  - `face_offsets` (len = faces + 1) into `corner_points`
///
/// Edit-mode adjacency (half-edge etc.) is a *derived* structure built from
/// this, not the storage format. Sculpting only touches `points`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    points: AttributeSet,
    faces: AttributeSet,
    face_offsets: Vec<u32>,
    corner_points: Vec<u32>,
    /// Edge creases in Blender's 0..=1 range, keyed by (low, high) point index, sorted, only
    /// values > 0. Sparse because almost every edge is smooth.
    #[serde(default)]
    creases: Vec<((u32, u32), f32)>,
    /// Edges that belong to no face (a line out of a vertex, from extruding it), as (low, high) point
    /// indices, sorted, no repeats. Older files have none.
    #[serde(default)]
    loose_edges: Vec<(u32, u32)>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self::from_polygons(Vec::new(), &[]).expect("empty mesh is valid")
    }
}

impl Mesh {
    pub fn from_polygons(positions: Vec<Vec3>, polys: &[&[u32]]) -> Result<Self, MeshError> {
        let n = positions.len();
        let mut face_offsets = Vec::with_capacity(polys.len() + 1);
        let mut corner_points = Vec::new();
        face_offsets.push(0);
        for (fi, poly) in polys.iter().enumerate() {
            if poly.len() < 3 {
                return Err(MeshError::FaceTooSmall { face: fi });
            }
            for &i in poly.iter() {
                if i as usize >= n {
                    return Err(MeshError::IndexOutOfRange { face: fi, index: i, points: n });
                }
            }
            corner_points.extend_from_slice(poly);
            face_offsets.push(corner_points.len() as u32);
        }
        let mut points = AttributeSet::new(n);
        points.insert(POSITION, AttrData::Vec3(positions)).expect("length matches");
        Ok(Self { points, faces: AttributeSet::new(polys.len()), face_offsets, corner_points, creases: Vec::new(), loose_edges: Vec::new() })
    }

    /// Axis-aligned cube spanning `-h..h` on each axis, outward CCW winding.
    pub fn cube(h: f32) -> Self {
        let p = |x: f32, y: f32, z: f32| Vec3::new(x * h, y * h, z * h);
        let positions = vec![
            p(-1., -1., -1.), p(1., -1., -1.), p(1., 1., -1.), p(-1., 1., -1.),
            p(-1., -1., 1.), p(1., -1., 1.), p(1., 1., 1.), p(-1., 1., 1.),
        ];
        let faces: [&[u32]; 6] = [
            &[0, 3, 2, 1], // -z
            &[4, 5, 6, 7], // +z
            &[0, 1, 5, 4], // -y
            &[3, 7, 6, 2], // +y
            &[1, 2, 6, 5], // +x
            &[0, 4, 7, 3], // -x
        ];
        Self::from_polygons(positions, &faces).expect("cube is valid")
    }

    /// Checks that the stored data is self-consistent, WITHOUT panicking: use it on a mesh that came
    /// from outside (a project file), because `face`, `positions` and the rest trust their data.
    pub fn validate(&self) -> Result<(), MeshError> {
        let bad = |why: String| Err(MeshError::Inconsistent(why));
        let Some(positions) = self.points.vec3s(POSITION) else {
            return bad("no position attribute".into());
        };
        let points = positions.len();
        if self.points.len() != points {
            return bad(format!("{} points but {} positions", self.points.len(), points));
        }
        let offsets = &self.face_offsets;
        if offsets.first() != Some(&0) {
            return bad("face offsets do not start at 0".into());
        }
        if offsets.last().map(|l| *l as usize) != Some(self.corner_points.len()) {
            return bad("face offsets do not end at the corner count".into());
        }
        if offsets.windows(2).any(|w| w[0] > w[1]) {
            return bad("face offsets go backwards".into());
        }
        let faces = offsets.len() - 1;
        if self.faces.len() != faces {
            return bad(format!("{} faces but {} face-attribute rows", faces, self.faces.len()));
        }
        for fi in 0..faces {
            let corners = &self.corner_points[offsets[fi] as usize..offsets[fi + 1] as usize];
            if corners.len() < 3 {
                return Err(MeshError::FaceTooSmall { face: fi });
            }
            if let Some(&index) = corners.iter().find(|&&c| c as usize >= points) {
                return Err(MeshError::IndexOutOfRange { face: fi, index, points });
            }
        }
        if let Some((a, b)) = self.loose_edges.iter().find(|(a, b)| *a as usize >= points || *b as usize >= points || a >= b) {
            return bad(format!("loose edge ({a}, {b}) is not a pair of points the mesh has"));
        }
        if let Some(((a, b), _)) = self.creases.iter().find(|((a, b), _)| *a as usize >= points || *b as usize >= points) {
            return bad(format!("crease ({a}, {b}) names a point the mesh does not have"));
        }
        Ok(())
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    pub fn points(&self) -> &AttributeSet {
        &self.points
    }
    pub fn points_mut(&mut self) -> &mut AttributeSet {
        &mut self.points
    }
    pub fn faces(&self) -> &AttributeSet {
        &self.faces
    }
    pub fn faces_mut(&mut self) -> &mut AttributeSet {
        &mut self.faces
    }

    /// Edges that belong to no face, sorted as (low, high).
    pub fn loose_edges(&self) -> &[(u32, u32)] {
        &self.loose_edges
    }

    /// Replaces the loose edges. They are sorted, repeats and zero-length pairs are dropped. Errors, changing
    /// nothing, when an end is not a point of the mesh.
    pub fn set_loose_edges(&mut self, edges: &[(u32, u32)]) -> Result<(), MeshError> {
        let n = self.point_count();
        if let Some((a, b)) = edges.iter().find(|(a, b)| *a as usize >= n || *b as usize >= n) {
            return Err(MeshError::Inconsistent(format!("loose edge ({a}, {b}) names a point the mesh does not have")));
        }
        let mut v: Vec<(u32, u32)> = edges.iter().filter(|(a, b)| a != b).map(|(a, b)| (*a.min(b), *a.max(b))).collect();
        v.sort_unstable();
        v.dedup();
        self.loose_edges = v;
        Ok(())
    }

    /// True when `a`-`b` is an edge of some face.
    pub fn has_edge(&self, a: u32, b: u32) -> bool {
        self.iter_faces().any(|f| (0..f.len()).any(|k| {
            let (x, y) = (f[k], f[(k + 1) % f.len()]);
            (x == a && y == b) || (x == b && y == a)
        }))
    }

    /// Set the crease of edge `a`-`b` (Blender's 0..=1: 0 smooth, 1 infinitely sharp, values in
    /// between are semi-sharp). Returns false, changing nothing, when `a`-`b` is not an edge.
    pub fn set_crease(&mut self, a: u32, b: u32, value: f32) -> bool {
        if !self.has_edge(a, b) {
            return false;
        }
        let key = (a.min(b), a.max(b));
        let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
        match self.creases.binary_search_by_key(&key, |c| c.0) {
            Ok(i) if v > 0.0 => self.creases[i].1 = v,
            Ok(i) => {
                self.creases.remove(i);
            }
            Err(i) if v > 0.0 => self.creases.insert(i, (key, v)),
            Err(_) => {}
        }
        true
    }

    /// Crease of edge `a`-`b` (0 when smooth or not an edge).
    pub fn crease(&self, a: u32, b: u32) -> f32 {
        let key = (a.min(b), a.max(b));
        self.creases.binary_search_by_key(&key, |c| c.0).map_or(0.0, |i| self.creases[i].1)
    }

    /// All creased edges, sorted, as ((low, high), crease in 0..=1).
    pub fn creases(&self) -> &[((u32, u32), f32)] {
        &self.creases
    }

    pub fn positions(&self) -> &[Vec3] {
        self.points.vec3s(POSITION).expect("mesh always has a position attribute")
    }
    /// The hot path for sculpting: mutate vertex positions in place.
    pub fn positions_mut(&mut self) -> &mut [Vec3] {
        self.points.vec3s_mut(POSITION).expect("mesh always has a position attribute")
    }

    /// Point indices of one face.
    pub fn face(&self, i: usize) -> &[u32] {
        &self.corner_points[self.face_offsets[i] as usize..self.face_offsets[i + 1] as usize]
    }
    pub fn iter_faces(&self) -> impl Iterator<Item = &[u32]> {
        (0..self.face_count()).map(|i| self.face(i))
    }

    /// Unit face normal via Newell's method (robust for non-planar polygons).
    pub fn face_normal(&self, i: usize) -> Vec3 {
        let pos = self.positions();
        let f = self.face(i);
        let mut n = Vec3::ZERO;
        for k in 0..f.len() {
            let a = pos[f[k] as usize];
            let b = pos[f[(k + 1) % f.len()] as usize];
            n.x += (a.y - b.y) * (a.z + b.z);
            n.y += (a.z - b.z) * (a.x + b.x);
            n.z += (a.x - b.x) * (a.y + b.y);
        }
        n.normalize_or_zero()
    }

    /// First hit of the ray `origin + t * dir` (t >= 0) with the surface, in this mesh's own space:
    /// polygons are fanned into triangles, both sides count (a closed mesh seen from inside is hit
    /// too). `dir` need not be unit length, `t` is in units of `dir`. A zero / NaN ray hits nothing.
    pub fn raycast(&self, origin: Vec3, dir: Vec3) -> Option<RayHit> {
        if !(dir.length_squared() > 0.0) || !origin.is_finite() || !dir.is_finite() {
            return None;
        }
        // Slab test against the bounds first: most objects in a scene are missed here.
        let (lo, hi) = self.bounds()?;
        let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
        for k in 0..3 {
            let (o, d) = (origin[k], dir[k]);
            if d == 0.0 {
                if o < lo[k] || o > hi[k] {
                    return None;
                }
            } else {
                let (a, b) = ((lo[k] - o) / d, (hi[k] - o) / d);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        if t0 > t1 * (1.0 + 1e-5) + 1e-6 {
            return None;
        }
        let pos = self.positions();
        let mut best: Option<RayHit> = None;
        for fi in 0..self.face_count() {
            let f = self.face(fi);
            for k in 1..f.len().saturating_sub(1) {
                let (a, b, c) = (pos[f[0] as usize], pos[f[k] as usize], pos[f[k + 1] as usize]);
                if let Some(t) = ray_triangle(origin, dir, a, b, c) {
                    if best.map_or(true, |h| t < h.t) {
                        best = Some(RayHit { t, face: fi });
                    }
                }
            }
        }
        best
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut it = self.positions().iter().copied();
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }
}

/// A ray / surface hit: distance along the ray (in units of its direction) and the face struck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub t: f32,
    pub face: usize,
}

/// Moeller-Trumbore, double sided; `Some(t)` for `t >= 0`.
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_edges_are_stored_validated_and_old_files_without_them_load() {
        let mut m = Mesh::cube(1.0);
        m.set_loose_edges(&[(3, 1), (1, 3), (2, 2)]).unwrap();
        assert_eq!(m.loose_edges(), &[(1, 3)]);
        assert!(m.validate().is_ok());
        assert!(m.set_loose_edges(&[(0, 99)]).is_err());
        assert_eq!(m.loose_edges(), &[(1, 3)], "a refused call changes nothing");
        let mut v: serde_json::Value = serde_json::to_value(&m).unwrap();
        assert!(v.as_object_mut().unwrap().remove("loose_edges").is_some());
        let old: Mesh = serde_json::from_value(v).unwrap();
        assert!(old.loose_edges().is_empty() && old.validate().is_ok());
    }
    use crate::attribute::{AttrError, AttrKind};
    use glam::Vec3;

    #[test]
    fn cube_has_expected_counts() {
        let m = Mesh::cube(1.0);
        assert_eq!((m.point_count(), m.face_count()), (8, 6));
        assert_eq!(m.bounds(), Some((Vec3::splat(-1.0), Vec3::splat(1.0))));
    }

    #[test]
    fn cube_normals_point_outward() {
        let m = Mesh::cube(1.0);
        for i in 0..m.face_count() {
            let f = m.face(i);
            let centroid = f.iter().map(|&p| m.positions()[p as usize]).sum::<Vec3>() / f.len() as f32;
            assert!(m.face_normal(i).dot(centroid) > 0.9, "face {i} winds inward");
        }
    }

    #[test]
    fn rejects_bad_topology() {
        let pos = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        assert_eq!(
            Mesh::from_polygons(pos.clone(), &[&[0, 1]]),
            Err(MeshError::FaceTooSmall { face: 0 })
        );
        assert!(matches!(
            Mesh::from_polygons(pos, &[&[0, 1, 9]]),
            Err(MeshError::IndexOutOfRange { index: 9, .. })
        ));
    }

    #[test]
    fn a_mesh_built_the_normal_way_validates_and_a_damaged_one_does_not() {
        assert_eq!(Mesh::cube(1.0).validate(), Ok(()));
        assert_eq!(Mesh::default().validate(), Ok(()));
        let json = serde_json::to_string(&Mesh::cube(1.0)).unwrap();
        let load = |v: serde_json::Value| serde_json::from_value::<Mesh>(v).unwrap();
        let tweak = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
            f(&mut v);
            load(v)
        };
        assert!(matches!(tweak(&|v| v["corner_points"][0] = 99.into()).validate(), Err(MeshError::IndexOutOfRange { index: 99, .. })));
        assert!(matches!(tweak(&|v| v["face_offsets"][1] = 100.into()).validate(), Err(MeshError::Inconsistent(_))));
        assert!(matches!(tweak(&|v| { v["face_offsets"] = serde_json::json!([0, 3, 2, 12]); }).validate(), Err(MeshError::Inconsistent(_))));
        assert!(matches!(tweak(&|v| { v["creases"] = serde_json::json!([[[0, 50], 1.0]]); }).validate(), Err(MeshError::Inconsistent(_))));
    }

    #[test]
    fn attribute_length_is_enforced() {
        let mut m = Mesh::cube(1.0);
        let err = m.points_mut().insert("mask", AttrData::F32(vec![0.0; 3])).unwrap_err();
        assert!(matches!(err, AttrError::LenMismatch { expected: 8, got: 3, .. }));
        // `ensure` creates a correctly sized column on first use (mask brush).
        m.points_mut().ensure("mask", AttrKind::F32).unwrap();
        assert_eq!(m.points().f32s("mask").unwrap().len(), 8);
        assert!(m.points_mut().ensure("mask", AttrKind::Vec3).is_err());
    }

    #[test]
    fn creases_are_stored_sparsely_and_only_on_real_edges() {
        let mut m = Mesh::cube(1.0);
        assert!(m.creases().is_empty());
        assert!(m.set_crease(1, 0, 0.5)); // either order
        assert!(m.set_crease(2, 3, 2.0)); // clamped to 1
        assert!(!m.set_crease(0, 2, 1.0)); // a face diagonal, not an edge
        assert_eq!(m.crease(0, 1), 0.5);
        assert_eq!(m.crease(3, 2), 1.0);
        assert_eq!(m.crease(0, 2), 0.0);
        assert_eq!(m.creases().len(), 2);
        assert!(m.set_crease(0, 1, 0.0)); // 0 clears it
        assert_eq!(m.creases(), &[((2, 3), 1.0)]);
        let again: Mesh = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(again, m);
    }

    #[test]
    fn sculpt_style_edit_in_place() {
        let mut m = Mesh::cube(1.0);
        m.positions_mut()[0] += Vec3::new(0.0, 0.0, 0.5);
        assert_eq!(m.positions()[0].z, -0.5);
    }
}
