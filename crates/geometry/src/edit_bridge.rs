//! The bridge between the two mesh forms: [`Mesh`] (what the document stores: flat attribute
//! arrays, `u32` indices) and [`EditMesh`] (what the modeling tools work on: `usize` indices, plain
//! arrays, a crease map). Every modeling tool is written against `EditMesh`, and only `Mesh` can live
//! in a document, so this is what lets a tool run as an undoable document change.

use crate::edit_ops::EditMesh;
use crate::mesh::{Mesh, MeshError};
use glam::Vec3;

impl EditMesh {
    /// The editing form of a stored mesh: positions, faces and creases. Other attributes (a sculpt
    /// mask, material indices) are not part of `EditMesh`; [`EditMesh::to_mesh`] can bring them back
    /// when the topology did not change.
    pub fn from_mesh(m: &Mesh) -> Self {
        Self {
            pos: m.positions().iter().map(|p| p.to_array()).collect(),
            faces: m.iter_faces().map(|f| f.iter().map(|v| *v as usize).collect()).collect(),
            creases: m.creases().iter().map(|((a, b), v)| ((*a as usize, *b as usize), *v)).collect(),
            loose: m.loose_edges().iter().map(|(a, b)| (*a as usize, *b as usize)).collect(),
        }
    }

    /// The stored form of this mesh. Errors when a face has fewer than three corners or points at a
    /// vertex that does not exist (nothing invalid is ever stored).
    ///
    /// With `base`, an edit that only moved vertices or changed creases (same points, same faces)
    /// keeps every other attribute of `base`. An edit that changed topology cannot map old attributes
    /// onto new points or faces, so the result then has positions, faces and creases only.
    pub fn to_mesh(&self, base: Option<&Mesh>) -> Result<Mesh, MeshError> {
        if let Some(b) = base.filter(|b| self.same_topology(b)) {
            let mut out = b.clone();
            for (dst, src) in out.positions_mut().iter_mut().zip(&self.pos) {
                *dst = Vec3::from_array(*src);
            }
            let old: Vec<(u32, u32)> = out.creases().iter().map(|(k, _)| *k).collect();
            for (a, b) in old {
                out.set_crease(a, b, 0.0);
            }
            self.write_creases(&mut out);
            self.write_loose(&mut out)?;
            return Ok(out);
        }
        let n = self.pos.len();
        let polys: Vec<Vec<u32>> = self
            .faces
            .iter()
            .enumerate()
            .map(|(fi, f)| {
                f.iter()
                    .map(|v| u32::try_from(*v).map_err(|_| MeshError::IndexOutOfRange { face: fi, index: u32::MAX, points: n }))
                    .collect()
            })
            .collect::<Result<_, _>>()?;
        let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
        let mut out = Mesh::from_polygons(self.pos.iter().map(|p| Vec3::from_array(*p)).collect(), &refs)?;
        self.write_creases(&mut out);
        self.write_loose(&mut out)?;
        Ok(out)
    }

    fn same_topology(&self, m: &Mesh) -> bool {
        self.pos.len() == m.point_count()
            && self.faces.len() == m.face_count()
            && self.loose.len() == m.loose_edges().len()
            && m.loose_edges().iter().all(|(a, b)| self.loose.contains(&(*a as usize, *b as usize)))
            && self.faces.iter().zip(m.iter_faces()).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| *x == *y as usize))
    }

    /// The loose edges that are not an edge of a face (one that became a face edge is just that).
    fn write_loose(&self, out: &mut Mesh) -> Result<(), MeshError> {
        let mut edges = vec![];
        for (a, b) in &self.loose {
            let (Ok(a), Ok(b)) = (u32::try_from(*a), u32::try_from(*b)) else { continue };
            if !self.has_edge(a as usize, b as usize) {
                edges.push((a, b));
            }
        }
        out.set_loose_edges(&edges)
    }

    /// Creases on edges the mesh has; entries for edges that no longer exist are dropped.
    fn write_creases(&self, out: &mut Mesh) {
        for ((a, b), v) in &self.creases {
            if let (Ok(a), Ok(b)) = (u32::try_from(*a), u32::try_from(*b)) {
                out.set_crease(a, b, *v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attribute::AttrData;

    #[test]
    fn a_mesh_survives_the_round_trip_exactly() {
        let mut m = Mesh::cube(1.5);
        assert!(m.set_crease(0, 1, 1.0));
        assert!(m.set_crease(4, 5, 0.4));
        let back = EditMesh::from_mesh(&m).to_mesh(None).unwrap();
        assert_eq!(back, m);
        // With the original as base the result is the same too.
        assert_eq!(EditMesh::from_mesh(&m).to_mesh(Some(&m)).unwrap(), m);
    }

    #[test]
    fn moving_vertices_keeps_the_other_attributes() {
        let mut m = Mesh::cube(1.0);
        m.points_mut().insert("mask", AttrData::F32((0..8).map(|i| i as f32 / 8.0).collect())).unwrap();
        let mut e = EditMesh::from_mesh(&m);
        e.pos[3] = [9.0, 9.0, 9.0];
        let moved = e.to_mesh(Some(&m)).unwrap();
        assert_eq!(moved.positions()[3], Vec3::new(9.0, 9.0, 9.0));
        assert_eq!(moved.points().f32s("mask").unwrap(), m.points().f32s("mask").unwrap());
        // Without the base the mask is gone: nothing else was stored.
        assert!(e.to_mesh(None).unwrap().points().f32s("mask").is_none());
    }

    #[test]
    fn crease_changes_replace_the_old_creases() {
        let mut m = Mesh::cube(1.0);
        m.set_crease(0, 1, 1.0);
        let mut e = EditMesh::from_mesh(&m);
        e.creases.clear();
        e.creases.insert((2, 3), 0.5);
        let out = e.to_mesh(Some(&m)).unwrap();
        assert_eq!(out.creases(), &[((2, 3), 0.5)]);
    }

    #[test]
    fn changed_topology_drops_attributes_but_stays_valid() {
        let mut m = Mesh::cube(1.0);
        m.points_mut().insert("mask", AttrData::F32(vec![1.0; 8])).unwrap();
        let mut e = EditMesh::from_mesh(&m);
        let top = e.faces.iter().position(|f| f.iter().all(|v| e.pos[*v][2] > 0.0)).unwrap();
        e.extrude(&crate::Selection::none(8).toggle_face(&EditMesh::from_mesh(&m), top)).unwrap();
        let out = e.to_mesh(Some(&m)).unwrap();
        assert_eq!((out.point_count(), out.face_count()), (12, 10));
        assert!(out.points().f32s("mask").is_none());
    }

    #[test]
    fn invalid_edit_meshes_are_refused() {
        let mut e = EditMesh::from_mesh(&Mesh::cube(1.0));
        e.faces.push(vec![0, 1]);
        assert_eq!(e.to_mesh(None), Err(MeshError::FaceTooSmall { face: 6 }));
        let mut e = EditMesh::from_mesh(&Mesh::cube(1.0));
        e.faces[0][0] = 99;
        assert!(matches!(e.to_mesh(None), Err(MeshError::IndexOutOfRange { index: 99, .. })));
    }
}
