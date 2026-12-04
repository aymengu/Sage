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

/// Where the viewer is: a point (perspective) or the view direction toward the viewer (orthographic).
#[derive(Clone, Copy, Debug)]
pub enum Eye {
    Point(V3),
    Dir(V3),
}

fn face_centre(pos: &[V3], f: &[usize]) -> V3 {
    let mut s = [0.0_f32; 3];
    for q in f {
        let p = pos[*q];
        s = [s[0] + p[0], s[1] + p[1], s[2] + p[2]];
    }
    let k = 1.0 / f.len() as f32;
    [s[0] * k, s[1] * k, s[2] * k]
}

fn valid_face(pos: &[V3], f: &[usize]) -> bool {
    f.len() >= 3 && f.iter().all(|v| *v < pos.len())
}

#[inline]
fn dot3(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn is_front(n: V3, cen: V3, eye: Eye) -> bool {
    match eye {
        Eye::Dir(d) => dot3(n, d) > 0.0,
        Eye::Point(e) => dot3(n, [e[0] - cen[0], e[1] - cen[1], e[2] - cen[2]]) > 0.0,
    }
}

/// Per face: does it face the viewer (outward normal by winding, see `outward_face_normals`)? A face with fewer
/// than 3 corners or a corner outside `pos` is never front. This is the plain version, computed from scratch.
pub fn front_flags(pos: &[V3], faces: &[Vec<usize>], eye: Eye) -> Vec<bool> {
    let normals = outward_face_normals(pos, faces);
    faces.iter().enumerate().map(|(k, f)| valid_face(pos, f) && is_front(normals[k], face_centre(pos, f), eye)).collect()
}

/// `front_flags` with the camera-independent part (each face's normal and centre) cached per thread, so an orbit
/// frame is one pass over two flat arrays instead of a gather through every face's corner list. Identical flags
/// (same arithmetic in the same order). The key is a fingerprint of the points and faces; a mesh is only given a
/// cache entry the SECOND time the same one comes in, so a mesh that changes every frame (a drag) never pays the
/// build and costs the plain version plus one fingerprint. Two meshes are kept per thread, least recently used out.
pub fn front_flags_cached(pos: &[V3], faces: &[Vec<usize>], eye: Eye) -> Vec<bool> {
    use std::cell::RefCell;
    use std::rc::Rc;
    // An invalid face has a zero normal and centre, so it is never front (dot = 0).
    struct Frame {
        n: Vec<V3>,
        cen: Vec<V3>,
    }
    struct Cache {
        frames: Vec<(u64, Rc<Frame>)>, // most recent first
        pending: u64,
    }
    thread_local! {
        static CACHE: RefCell<Cache> = const { RefCell::new(Cache { frames: Vec::new(), pending: 0 }) };
    }
    if faces.len() < 20_000 {
        return front_flags(pos, faces, eye);
    }
    let key = crate::fast::Fp::new().usize(pos.len()).points(pos).faces(faces).finish();
    let hit = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let i = c.frames.iter().position(|(k, _)| *k == key)?;
        let e = c.frames.remove(i);
        let t = e.1.clone();
        c.frames.insert(0, e);
        Some(t)
    });
    let flags = |fr: &Frame| -> Vec<bool> { fr.n.iter().zip(&fr.cen).map(|(n, c)| is_front(*n, *c, eye)).collect() };
    if let Some(fr) = hit {
        return flags(&fr);
    }
    let second_sight = CACHE.with(|c| std::mem::replace(&mut c.borrow_mut().pending, key) == key);
    if !second_sight {
        return front_flags(pos, faces, eye);
    }
    let mut n = outward_face_normals(pos, faces);
    let mut cen = Vec::with_capacity(faces.len());
    for (k, f) in faces.iter().enumerate() {
        if valid_face(pos, f) {
            cen.push(face_centre(pos, f));
        } else {
            n[k] = [0.0; 3];
            cen.push([0.0; 3]);
        }
    }
    let fr = Rc::new(Frame { n, cen });
    let out = flags(&fr);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.frames.insert(0, (key, fr));
        c.frames.truncate(2);
    });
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

    #[test]
    fn cached_front_flags_match_the_plain_ones() {
        // Big enough for the cache (>= 20 000 faces): a grid of quads, some triangles, a short face, an out-of-range one.
        let n = 160usize;
        let id = |i: usize, j: usize| i * (n + 1) + j;
        let mut pos: Vec<V3> = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                pos.push([i as f32 * 0.1, j as f32 * 0.1, ((i * 7 + j * 3) % 5) as f32 * 0.05]);
            }
        }
        let mut faces: Vec<Vec<usize>> = Vec::new();
        for i in 0..n {
            for j in 0..n {
                faces.push(vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)]);
            }
        }
        faces[3] = vec![0, 1, 2];
        faces[4] = vec![0, 1];
        faces[5] = vec![0, 1, 999_999];
        faces[6].reverse();
        assert!(faces.len() >= 20_000);
        let eyes = [Eye::Point([3.0, 4.0, 5.0]), Eye::Point([-3.0, 1.0, -5.0]), Eye::Dir([0.0, 0.0, 1.0]), Eye::Dir([0.3, -0.2, -1.0])];
        for round in 0..4 {
            for e in eyes {
                assert_eq!(front_flags_cached(&pos, &faces, e), front_flags(&pos, &faces, e), "round {round} {e:?} (1st miss, 2nd builds, later hit)");
            }
        }
        assert!(!front_flags(&pos, &faces, eyes[0])[4] && !front_flags(&pos, &faces, eyes[0])[5]);
        // A changed point or face must not reuse the old normals.
        pos[id(10, 10)][2] += 3.0;
        faces[100].reverse();
        for _ in 0..3 {
            for e in eyes {
                assert_eq!(front_flags_cached(&pos, &faces, e), front_flags(&pos, &faces, e), "changed mesh {e:?}");
            }
        }
        // An inside-out closed mesh keeps its whole-mesh flip through the cache.
        let (p, mut f) = l_prism();
        for x in &mut f {
            x.reverse();
        }
        assert_eq!(front_flags_cached(&p, &f, eyes[0]), front_flags(&p, &f, eyes[0]));
    }
}
