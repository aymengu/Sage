//! Face normals that point OUT of the solid, from the winding of the faces.
//!
//! The editor used to flip a face's normal when it pointed toward the middle of the whole mesh. That is
//! only right for convex shapes: on an extruded or stepped mesh (an L, a column on a plate) a wall of the
//! notch faces the middle, got flipped, and the viewport then drew edges that were behind solid faces and
//! picked the wrong faces. Faces here are wound counter-clockwise seen from outside, so the winding gives
//! the answer; only a CLOSED mesh that is wound inside out (negative volume) is turned around as a whole.

type V3 = [f32; 3];

fn is_closed(faces: &[Vec<usize>]) -> bool {
    let mut edges: crate::fast::FastMap<(usize, usize), u32> = Default::default();
    for f in faces {
        for j in 0..f.len() {
            let (a, b) = (f[j], f[(j + 1) % f.len()]);
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    !faces.is_empty() && edges.values().all(|c| *c == 2)
}

/// One unit normal per face (zero for a degenerate face), pointing out of the solid by winding.
pub fn outward_face_normals(pos: &[V3], faces: &[Vec<usize>]) -> Vec<V3> {
    let mut out = Vec::with_capacity(faces.len());
    let mut volume = 0.0_f64;
    for f in faces {
        let (mut n, mut c) = ([0.0_f32; 3], [0.0_f32; 3]);
        for j in 0..f.len() {
            let (a, b) = (f[j], f[(j + 1) % f.len()]);
            let (Some(p), Some(q)) = (pos.get(a), pos.get(b)) else { continue };
            n[0] += (p[1] - q[1]) * (p[2] + q[2]);
            n[1] += (p[2] - q[2]) * (p[0] + q[0]);
            n[2] += (p[0] - q[0]) * (p[1] + q[1]);
            for i in 0..3 {
                c[i] += p[i] / f.len() as f32;
            }
        }
        volume += (n[0] * c[0] + n[1] * c[1] + n[2] * c[2]) as f64 / 6.0;
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        out.push(if l > 1e-12 && l.is_finite() { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0; 3] });
    }
    // The "is it closed" test hashes every edge, which was most of the cost on a big mesh; only a mesh with a
    // negative signed volume needs the answer, and that is rare.
    if volume < 0.0 && is_closed(faces) {
        for n in &mut out {
            *n = [-n[0], -n[1], -n[2]];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed L-shaped prism (concave), wound outward.
    fn l_prism() -> (Vec<V3>, Vec<Vec<usize>>) {
        let l = [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 4.0], [0.0, 4.0]];
        let mut pos: Vec<V3> = l.iter().map(|p| [p[0], p[1], 0.0]).collect();
        pos.extend(l.iter().map(|p| [p[0], p[1], 1.0]));
        let mut faces: Vec<Vec<usize>> = vec![(0..6).rev().collect(), (6..12).collect()];
        for i in 0..6 {
            let j = (i + 1) % 6;
            faces.push(vec![i, j, 6 + j, 6 + i]);
        }
        (pos, faces)
    }

    #[test]
    fn a_wall_of_the_notch_keeps_pointing_into_the_notch() {
        let (pos, faces) = l_prism();
        let n = outward_face_normals(&pos, &faces);
        assert_eq!(n[0], [0.0, 0.0, -1.0]);
        assert_eq!(n[1], [0.0, 0.0, 1.0]);
        // Side 2 -> 3 is the wall along y = 1 from x = 4 to 1: outside is +y (into the notch), even though
        // that wall's centre lies on the far side of the mesh middle from where a centroid test expects.
        assert_eq!(n[2 + 2], [0.0, 1.0, 0.0]);
        // Side 3 -> 4 is the wall along x = 1: outside is +x.
        assert_eq!(n[2 + 3], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_closed_mesh_wound_inside_out_is_turned_around_whole() {
        let (pos, mut faces) = l_prism();
        for f in &mut faces {
            f.reverse();
        }
        let n = outward_face_normals(&pos, &faces);
        assert_eq!(n[1], [0.0, 0.0, 1.0]);
        assert_eq!(n[2 + 2], [0.0, 1.0, 0.0]);
    }

    #[test]
    fn an_open_mesh_keeps_its_winding_and_junk_is_safe() {
        let pos: Vec<V3> = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(outward_face_normals(&pos, &[vec![0, 1, 2, 3]])[0], [0.0, 0.0, 1.0]);
        assert_eq!(outward_face_normals(&pos, &[vec![3, 2, 1, 0]])[0], [0.0, 0.0, -1.0]);
        assert!(outward_face_normals(&pos, &[]).is_empty());
        assert_eq!(outward_face_normals(&pos, &[vec![0, 1]])[0], [0.0; 3]);
        assert_eq!(outward_face_normals(&pos, &[vec![0, 9, 2]])[0].len(), 3);
    }
}
