//! Edit-mode selection: vertex, edge and face select modes.
//!
//! A [`Selection`] always holds all three kinds, derived from whatever was picked. This matters in
//! edge and face mode: two opposite faces of a cube touch all eight vertices, yet only those two faces
//! are selected, so the modeling tools must not rebuild the selection from the vertices.

use std::collections::BTreeSet;

use crate::edit_ops::EditMesh;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectMode {
    #[default]
    Vertex,
    Edge,
    Face,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    /// One flag per vertex.
    pub verts: Vec<bool>,
    /// Selected edges as (low, high) vertex indices.
    pub edges: BTreeSet<(usize, usize)>,
    /// Selected face indices.
    pub faces: BTreeSet<usize>,
}

fn face_edges(f: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    (0..f.len()).map(|k| {
        let (a, b) = (f[k], f[(k + 1) % f.len()]);
        (a.min(b), a.max(b))
    })
}

impl Selection {
    /// Nothing selected, for a mesh with `n` vertices.
    pub fn none(n: usize) -> Self {
        Self { verts: vec![false; n], ..Self::default() }
    }

    /// Vertex mode: an edge or face is selected when all its vertices are.
    pub fn from_verts(m: &EditMesh, verts: Vec<bool>) -> Self {
        let mut verts = verts;
        verts.resize(m.pos.len(), false);
        let edges = m.selected_edges(&verts).into_iter().collect();
        let faces = m.selected_faces(&verts).into_iter().collect();
        Self { verts, edges, faces }
    }

    /// Edge mode: a face is selected when all its edges are. Edges the mesh does not have are dropped.
    pub fn from_edges(m: &EditMesh, picked: &BTreeSet<(usize, usize)>) -> Self {
        let mut s = Self::none(m.pos.len());
        for (i, f) in m.faces.iter().enumerate() {
            for e in face_edges(f) {
                if picked.contains(&e) {
                    s.edges.insert(e);
                    s.verts[e.0] = true;
                    s.verts[e.1] = true;
                }
            }
            if f.len() >= 3 && face_edges(f).all(|e| picked.contains(&e)) {
                s.faces.insert(i);
            }
        }
        s
    }

    /// Face mode: the picked faces with their edges and vertices.
    pub fn from_faces(m: &EditMesh, picked: &BTreeSet<usize>) -> Self {
        let mut s = Self::none(m.pos.len());
        for i in picked {
            let Some(f) = m.faces.get(*i).filter(|f| f.len() >= 3) else { continue };
            s.faces.insert(*i);
            s.edges.extend(face_edges(f));
            for v in f {
                s.verts[*v] = true;
            }
        }
        s
    }

    /// The selection as seen after switching to `mode`: going up (vertex to edge to face) keeps only
    /// complete edges or faces, going down keeps everything.
    pub fn to_mode(&self, m: &EditMesh, mode: SelectMode) -> Self {
        match mode {
            SelectMode::Vertex => Self::from_verts(m, self.verts.clone()),
            SelectMode::Edge => Self::from_edges(m, &self.edges),
            SelectMode::Face => Self::from_faces(m, &self.faces),
        }
    }

    /// Adds or removes one vertex, edge or face, whichever `mode` picks.
    pub fn toggle_vert(&self, m: &EditMesh, v: usize) -> Self {
        let mut verts = self.verts.clone();
        verts.resize(m.pos.len(), false);
        if let Some(b) = verts.get_mut(v) {
            *b = !*b;
        }
        Self::from_verts(m, verts)
    }

    pub fn toggle_edge(&self, m: &EditMesh, a: usize, b: usize) -> Self {
        let mut edges = self.edges.clone();
        let e = (a.min(b), a.max(b));
        if !edges.remove(&e) {
            edges.insert(e);
        }
        Self::from_edges(m, &edges)
    }

    pub fn toggle_face(&self, m: &EditMesh, f: usize) -> Self {
        let mut faces = self.faces.clone();
        if !faces.remove(&f) {
            faces.insert(f);
        }
        Self::from_faces(m, &faces)
    }

    pub fn vert_count(&self) -> usize {
        self.verts.iter().filter(|b| **b).count()
    }
}

/// What a modeling operation works on: plain vertex flags, or a [`Selection`] that remembers exactly
/// which edges and faces were picked.
pub trait Picked {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize>;
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)>;
}

impl Picked for [bool] {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        m.selected_faces(self)
    }
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)> {
        m.selected_edges(self)
    }
}

impl Picked for Vec<bool> {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        m.selected_faces(self)
    }
    fn edges_in(&self, m: &EditMesh) -> Vec<(usize, usize)> {
        m.selected_edges(self)
    }
}

impl Picked for Selection {
    fn faces_in(&self, m: &EditMesh) -> Vec<usize> {
        self.faces.iter().copied().filter(|i| *i < m.faces.len()).collect()
    }
    fn edges_in(&self, _: &EditMesh) -> Vec<(usize, usize)> {
        self.edges.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faces: 0 bottom, 1 top, 2 front, 3 back, 4 right, 5 left.
    fn cube() -> EditMesh {
        let pos = vec![
            [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
            [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
        ];
        let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
        EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect())
    }

    fn counts(s: &Selection) -> (usize, usize, usize) {
        (s.vert_count(), s.edges.len(), s.faces.len())
    }

    #[test]
    fn opposite_faces_stay_two_faces() {
        let m = cube();
        let s = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 1);
        assert_eq!(counts(&s), (8, 8, 2));
        assert_eq!(counts(&s.to_mode(&m, SelectMode::Face)), (8, 8, 2));
        // Going down to vertex mode keeps the vertices, which then cover the whole cube.
        assert_eq!(counts(&s.to_mode(&m, SelectMode::Vertex)), (8, 12, 6));
        assert_eq!(counts(&s.toggle_face(&m, 0)), (4, 4, 1));
    }

    #[test]
    fn two_opposite_edges_are_not_a_face() {
        let m = cube();
        let s = Selection::none(8).toggle_edge(&m, 5, 4).toggle_edge(&m, 6, 7);
        assert_eq!(counts(&s), (4, 2, 0));
        let all = s.toggle_edge(&m, 5, 6).toggle_edge(&m, 7, 4);
        assert_eq!(counts(&all), (4, 4, 1));
        assert_eq!(counts(&all.toggle_edge(&m, 4, 5)), (4, 3, 0));
    }

    #[test]
    fn switching_up_drops_incomplete_pieces() {
        let m = cube();
        let one = Selection::none(8).toggle_vert(&m, 4);
        assert_eq!(counts(&one.to_mode(&m, SelectMode::Edge)), (0, 0, 0));
        let edge = one.toggle_vert(&m, 5);
        assert_eq!(counts(&edge.to_mode(&m, SelectMode::Edge)), (2, 1, 0));
        assert_eq!(counts(&edge.to_mode(&m, SelectMode::Face)), (0, 0, 0));
    }

    #[test]
    fn unknown_edges_and_faces_are_ignored() {
        let m = cube();
        assert_eq!(counts(&Selection::none(8).toggle_edge(&m, 0, 6)), (0, 0, 0));
        assert_eq!(counts(&Selection::none(8).toggle_face(&m, 99)), (0, 0, 0));
    }

    #[test]
    fn extrude_and_inset_work_on_the_picked_faces_only() {
        for inset in [false, true] {
            let mut m = cube();
            let s = Selection::none(8).toggle_face(&m, 0).toggle_face(&m, 1);
            let new = if inset { m.inset(&s, 0.3) } else { m.extrude(&s) }.unwrap();
            // Two faces, each gaining 4 vertices and a ring of 4 quads. (As vertex flags this
            // selection would have meant all six faces.)
            assert_eq!((m.pos.len(), m.faces.len(), new.len()), (16, 14, 8));
            // The picked faces keep their indices, so they can stay selected.
            let after = Selection::from_faces(&m, &s.faces);
            assert_eq!(counts(&after), (8, 8, 2));
            assert!(after.verts.iter().enumerate().all(|(v, on)| *on == new.contains(&v)));
        }
    }

    #[test]
    fn bevel_takes_only_the_picked_edges() {
        let mut picked = cube();
        let s = Selection::none(8).toggle_edge(&picked, 4, 5).toggle_edge(&picked, 6, 7);
        picked.bevel(&s, 0.2).unwrap();
        // One strip per picked edge; the same four vertices as flags would bevel the whole top outline.
        assert_eq!(picked.faces.len(), 8);
        let mut flagged = cube();
        flagged.bevel(&s.verts, 0.2).unwrap();
        assert!(flagged.faces.len() > picked.faces.len());
    }
}
