//! Small, fast helpers for the per-frame overlay work on big meshes: a cheap fingerprint to tell when a
//! cached result is still valid, a fast hasher for edge sets, and the silhouette edges of a mesh.
//! Pure maths, no UI or GPU.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A 64-bit multiply-rotate hasher (FxHash style). Much faster than the default SipHash and good enough for
/// vertex-index keys; it is NOT safe against hostile input, which a mesh edge set never is.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

const K: u64 = 0x517c_c1b7_2722_0a95;

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(K);
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x as u64);
    }
}

pub type FastSet<T> = HashSet<T, BuildHasherDefault<FxHasher>>;
pub type FastMap<K2, V> = HashMap<K2, V, BuildHasherDefault<FxHasher>>;

/// A running fingerprint: feed it every number a cached result depends on and compare the final values.
#[derive(Clone, Copy)]
pub struct Fp(u64);

impl Default for Fp {
    fn default() -> Self {
        Self::new()
    }
}

impl Fp {
    pub fn new() -> Self {
        Fp(0xcbf2_9ce4_8422_2325)
    }
    pub fn u64(&mut self, x: u64) -> &mut Self {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(K);
        self
    }
    pub fn usize(&mut self, x: usize) -> &mut Self {
        self.u64(x as u64)
    }
    pub fn bool(&mut self, x: bool) -> &mut Self {
        self.u64(x as u64)
    }
    pub fn f32(&mut self, x: f32) -> &mut Self {
        self.u64(x.to_bits() as u64)
    }
    pub fn v3(&mut self, p: [f32; 3]) -> &mut Self {
        self.f32(p[0]).f32(p[1]).f32(p[2])
    }
    /// Every point of a slice. Four independent hash chains run side by side, so the processor is not stuck waiting
    /// on one multiply after another (several times faster than `v3` in a loop on a big mesh).
    pub fn points(&mut self, ps: &[[f32; 3]]) -> &mut Self {
        let mut l = [self.0, self.0 ^ 0x9e37_79b9_7f4a_7c15, self.0.rotate_left(17), self.0.rotate_left(41)];
        let mut chunks = ps.chunks_exact(4);
        for c in &mut chunks {
            for i in 0..4 {
                let p = c[i];
                let xy = p[0].to_bits() as u64 | (p[1].to_bits() as u64) << 32;
                l[i] = (l[i].rotate_left(5) ^ xy).wrapping_mul(K);
                l[i] = (l[i].rotate_left(5) ^ p[2].to_bits() as u64).wrapping_mul(K);
            }
        }
        for p in chunks.remainder() {
            let xy = p[0].to_bits() as u64 | (p[1].to_bits() as u64) << 32;
            l[0] = (l[0].rotate_left(5) ^ xy).wrapping_mul(K);
            l[0] = (l[0].rotate_left(5) ^ p[2].to_bits() as u64).wrapping_mul(K);
        }
        self.usize(ps.len());
        for x in l {
            self.u64(x);
        }
        self
    }

    /// Every face (its length and corner indices). Each face is hashed on its own and then folded in, so the
    /// processor can work on neighbouring faces at the same time.
    pub fn faces(&mut self, faces: &[Vec<usize>]) -> &mut Self {
        let mut acc = self.0 ^ faces.len() as u64;
        for f in faces {
            let mut h = f.len() as u64;
            for v in f {
                h = (h.rotate_left(5) ^ *v as u64).wrapping_mul(K);
            }
            acc = (acc.rotate_left(5) ^ h).wrapping_mul(K);
        }
        self.0 = acc;
        self
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

/// The edges of a mesh that make up its outline from the camera: an edge between a front-facing and a
/// back-facing face, and an open border edge of a front-facing face. `front[k]` says whether face `k`
/// looks at the camera. Each edge is `(low, high)`; the order is the order edges are first met.
pub fn silhouette_edges(faces: &[Vec<usize>], front: &[bool], vert_count: usize) -> Vec<(usize, usize)> {
    // edge -> index into `info`: (touches a front face, touches a back face, faces on it)
    let mut ix: FastMap<(usize, usize), usize> = FastMap::default();
    ix.reserve(faces.len() * 2);
    let mut keys: Vec<(usize, usize)> = Vec::with_capacity(faces.len() * 2);
    let mut info: Vec<(bool, bool, u32)> = Vec::with_capacity(faces.len() * 2);
    for (k, f) in faces.iter().enumerate() {
        if f.len() < 3 || f.iter().any(|v| *v >= vert_count) {
            continue;
        }
        let is_front = front.get(k).copied().unwrap_or(false);
        for j in 0..f.len() {
            let (a, b) = (f[j], f[(j + 1) % f.len()]);
            let key = (a.min(b), a.max(b));
            let i = *ix.entry(key).or_insert_with(|| {
                keys.push(key);
                info.push((false, false, 0));
                keys.len() - 1
            });
            let e = &mut info[i];
            e.0 |= is_front;
            e.1 |= !is_front;
            e.2 += 1;
        }
    }
    keys.into_iter().zip(info).filter(|(_, (fr, bk, n))| (*fr && *bk) || (*n == 1 && *fr)).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_changes_with_any_value_and_order() {
        let base = *Fp::new().f32(1.0).f32(2.0).usize(3);
        assert_eq!(base.finish(), Fp::new().f32(1.0).f32(2.0).usize(3).finish());
        assert_ne!(base.finish(), Fp::new().f32(1.0).f32(2.0).usize(4).finish());
        assert_ne!(base.finish(), Fp::new().f32(2.0).f32(1.0).usize(3).finish());
        assert_ne!(Fp::new().f32(0.0).finish(), Fp::new().f32(-0.0).finish(), "a sign flip is a change");
    }

    #[test]
    fn points_and_faces_fingerprints_see_every_change() {
        let pts: Vec<[f32; 3]> = (0..11).map(|i| [i as f32, 2.0 * i as f32, -(i as f32)]).collect();
        let key = |p: &[[f32; 3]]| Fp::new().points(p).finish();
        assert_eq!(key(&pts), key(&pts.clone()));
        for i in 0..pts.len() {
            let mut q = pts.clone();
            q[i][2] += 0.5;
            assert_ne!(key(&pts), key(&q), "point {i}");
        }
        assert_ne!(key(&pts), key(&pts[..10]));
        let faces = vec![vec![0, 1, 2, 3], vec![4, 5, 6], vec![7, 8, 9, 10]];
        let fk = |f: &[Vec<usize>]| Fp::new().faces(f).finish();
        assert_eq!(fk(&faces), fk(&faces.clone()));
        let mut g = faces.clone();
        g[1][2] = 7;
        assert_ne!(fk(&faces), fk(&g));
        let mut h = faces.clone();
        h.swap(0, 2);
        assert_ne!(fk(&faces), fk(&h), "face order is a change");
        assert_ne!(fk(&[vec![0, 1], vec![2, 3]]), fk(&[vec![0, 1, 2, 3]]), "where a face ends matters");
    }

    #[test]
    fn fast_set_behaves_like_a_set() {
        let mut s: FastSet<(usize, usize)> = FastSet::default();
        assert!(s.insert((1, 2)));
        assert!(!s.insert((1, 2)));
        assert!(s.insert((2, 1)));
        assert_eq!(s.len(), 2);
    }

    fn cube() -> Vec<Vec<usize>> {
        vec![vec![0, 3, 2, 1], vec![4, 5, 6, 7], vec![0, 1, 5, 4], vec![1, 2, 6, 5], vec![2, 3, 7, 6], vec![3, 0, 4, 7]]
    }

    #[test]
    fn a_cube_seen_from_the_top_has_the_four_top_edges_as_outline() {
        // faces 1 (top) and 2..=5 (sides) front, face 0 (bottom) back: outline = the 4 edges between bottom and sides.
        let front = [false, true, true, true, true, true];
        let e = silhouette_edges(&cube(), &front, 8);
        assert_eq!(e.len(), 4);
        let mut got: Vec<_> = e.clone();
        got.sort();
        assert_eq!(got, vec![(0, 1), (0, 3), (1, 2), (2, 3)]);
    }

    #[test]
    fn an_open_quad_facing_the_camera_outlines_its_border_and_one_facing_away_does_not() {
        let quad = vec![vec![0, 1, 2, 3]];
        assert_eq!(silhouette_edges(&quad, &[true], 4).len(), 4);
        assert!(silhouette_edges(&quad, &[false], 4).is_empty());
    }

    #[test]
    fn bad_faces_are_skipped() {
        let faces = vec![vec![0, 1], vec![0, 1, 9]];
        assert!(silhouette_edges(&faces, &[true, true], 3).is_empty());
    }
}
