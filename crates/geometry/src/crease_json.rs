//! Importer for the cage JSON written by the Blender crease-export script:
//! `{"vertices": [[x,y,z]..], "faces": [[i..]..], "edges": [{"v": [a, b], "crease": 0..1}..]}`.
//! OBJ cannot store creases, so this is how creased meshes (and Blender's reference cages) come in.

use crate::mesh::{Mesh, MeshError};
use glam::Vec3;
use serde::Deserialize;
use std::fmt;

#[derive(Debug)]
pub enum CreaseJsonError {
    Json(String),
    Mesh(MeshError),
    /// A crease names two points that are not an edge of any face.
    NotAnEdge { a: u32, b: u32 },
}

impl fmt::Display for CreaseJsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "invalid cage JSON: {e}"),
            Self::Mesh(e) => write!(f, "invalid mesh: {e}"),
            Self::NotAnEdge { a, b } => write!(f, "crease on {a}-{b}, which is not an edge"),
        }
    }
}
impl std::error::Error for CreaseJsonError {}

#[derive(Deserialize)]
struct Edge {
    v: [u32; 2],
    #[serde(default)]
    crease: f32,
}

#[derive(Deserialize)]
struct Doc {
    vertices: Vec<[f32; 3]>,
    faces: Vec<Vec<u32>>,
    #[serde(default)]
    edges: Vec<Edge>,
}

/// Parse a cage JSON into a [`Mesh`] with its creases.
pub fn parse_crease_json(text: &str) -> Result<Mesh, CreaseJsonError> {
    let doc: Doc = serde_json::from_str(text).map_err(|e| CreaseJsonError::Json(e.to_string()))?;
    let pos = doc.vertices.iter().map(|p| Vec3::from(*p)).collect();
    let refs: Vec<&[u32]> = doc.faces.iter().map(|f| f.as_slice()).collect();
    let mut mesh = Mesh::from_polygons(pos, &refs).map_err(CreaseJsonError::Mesh)?;
    for e in &doc.edges {
        if !mesh.set_crease(e.v[0], e.v[1], e.crease) {
            return Err(CreaseJsonError::NotAnEdge { a: e.v[0], b: e.v[1] });
        }
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vertices_faces_and_creases() {
        let m = parse_crease_json(r#"{"vertices":[[0,0,0],[1,0,0],[1,1,0],[0,1,0]],"faces":[[0,1,2,3]],
            "edges":[{"v":[1,0],"crease":0.5},{"v":[1,2],"crease":0.0}]}"#).unwrap();
        assert_eq!((m.point_count(), m.face_count()), (4, 1));
        assert_eq!(m.creases(), &[((0, 1), 0.5)]);
    }

    #[test]
    fn rejects_creases_off_the_mesh_and_bad_json() {
        let bad = r#"{"vertices":[[0,0,0],[1,0,0],[1,1,0],[0,1,0]],"faces":[[0,1,2,3]],"edges":[{"v":[0,2],"crease":1.0}]}"#;
        assert!(matches!(parse_crease_json(bad), Err(CreaseJsonError::NotAnEdge { a: 0, b: 2 })));
        assert!(matches!(parse_crease_json("{"), Err(CreaseJsonError::Json(_))));
    }
}
