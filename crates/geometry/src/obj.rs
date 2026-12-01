//! Wavefront OBJ importer (positions + polygon faces only).
//!
//! Reads `v` and `f` records. Faces keep their polygon size (no triangulation),
//! negative (relative) indices are supported, `v/vt/vn` corner syntax is
//! accepted but only the position index is used. Everything else (`vt`, `vn`,
//! `o`, `g`, `usemtl`, `s`, comments, ...) is ignored.

use crate::mesh::{Mesh, MeshError};
use glam::Vec3;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum ObjError {
    BadNumber { line: usize },
    BadVertex { line: usize },
    BadIndex { line: usize },
    Mesh(MeshError),
}

impl fmt::Display for ObjError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadNumber { line } => write!(f, "line {line}: invalid number"),
            Self::BadVertex { line } => write!(f, "line {line}: vertex needs 3 coordinates"),
            Self::BadIndex { line } => write!(f, "line {line}: invalid face index"),
            Self::Mesh(e) => write!(f, "invalid mesh: {e}"),
        }
    }
}
impl std::error::Error for ObjError {}

impl From<MeshError> for ObjError {
    fn from(e: MeshError) -> Self {
        Self::Mesh(e)
    }
}

pub fn parse_obj(text: &str) -> Result<Mesh, ObjError> {
    let mut positions: Vec<Vec3> = Vec::new();
    let mut faces: Vec<Vec<u32>> = Vec::new();

    for (ln, raw) in text.lines().enumerate() {
        let line_no = ln + 1;
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let mut c = [0.0f32; 3];
                for slot in c.iter_mut() {
                    let tok = it.next().ok_or(ObjError::BadVertex { line: line_no })?;
                    *slot = tok.parse().map_err(|_| ObjError::BadNumber { line: line_no })?;
                }
                positions.push(Vec3::from(c));
            }
            Some("f") => {
                let mut poly = Vec::new();
                for tok in it {
                    let first = tok.split('/').next().unwrap_or("");
                    let idx: i64 = first.parse().map_err(|_| ObjError::BadIndex { line: line_no })?;
                    let resolved = if idx > 0 {
                        idx - 1
                    } else if idx < 0 {
                        positions.len() as i64 + idx
                    } else {
                        return Err(ObjError::BadIndex { line: line_no });
                    };
                    if resolved < 0 {
                        return Err(ObjError::BadIndex { line: line_no });
                    }
                    poly.push(resolved as u32);
                }
                faces.push(poly);
            }
            _ => {}
        }
    }

    let refs: Vec<&[u32]> = faces.iter().map(|f| f.as_slice()).collect();
    Ok(Mesh::from_polygons(positions, &refs)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quad_and_triangle() {
        let m = parse_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nf 1 2 3 4\nf 1 2 5\n").unwrap();
        assert_eq!(m.point_count(), 5);
        assert_eq!(m.face_count(), 2);
        assert_eq!(m.face(0), &[0, 1, 2, 3]);
        assert_eq!(m.face(1), &[0, 1, 4]);
    }

    #[test]
    fn corner_syntax_comments_and_ignored_records() {
        let src = "# comment\no thing\nv 0 0 0 # trailing\nv 1 0 0\nv 0 1 0\nvn 0 0 1\nvt 0 0\nusemtl m\nf 1/1/1 2/2/1 3//1\n";
        let m = parse_obj(src).unwrap();
        assert_eq!((m.point_count(), m.face_count()), (3, 1));
        assert_eq!(m.face(0), &[0, 1, 2]);
    }

    #[test]
    fn negative_indices_are_relative() {
        let m = parse_obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3 -2 -1\n").unwrap();
        assert_eq!(m.face(0), &[0, 1, 2]);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(matches!(parse_obj("v 0 0\n"), Err(ObjError::BadVertex { line: 1 })));
        assert!(matches!(parse_obj("v a 0 0\n"), Err(ObjError::BadNumber { line: 1 })));
        assert!(matches!(parse_obj("v 0 0 0\nf 0 1 1\n"), Err(ObjError::BadIndex { line: 2 })));
        assert!(matches!(parse_obj("v 0 0 0\nf 1 2 3\n"), Err(ObjError::Mesh(MeshError::IndexOutOfRange { .. }))));
        assert!(matches!(parse_obj("v 0 0 0\nv 1 0 0\nf 1 2\n"), Err(ObjError::Mesh(MeshError::FaceTooSmall { .. }))));
    }

    #[test]
    fn cube_round_trip_shape() {
        let src = "v -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n\
                   f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
        let m = parse_obj(src).unwrap();
        assert_eq!((m.point_count(), m.face_count()), (8, 6));
        let (lo, hi) = m.bounds().unwrap();
        assert_eq!((lo, hi), (Vec3::splat(-1.0), Vec3::splat(1.0)));
    }
}
