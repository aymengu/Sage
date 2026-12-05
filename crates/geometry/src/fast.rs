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
    // Open-addressing tables keyed on the packed (low, high) edge, one flag byte per slot, no per-edge allocation
    // and no second lookup. Big meshes are split by edge hash into one part per thread: every thread walks the
    // faces and keeps only the edges of its part, so the random memory traffic is shared out. Each result carries
    // the (face, corner) where the edge was first met; sorting by that gives the same order as one thread.
    let total: usize = faces.iter().filter(|f| f.len() >= 3).map(|f| f.len()).sum();
    if total == 0 || vert_count >= 1 << 31 {
        return silhouette_edges_slow(faces, front, vert_count);
    }
    let parts = if total < 200_000 { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8) };
    let mut found: Vec<(u64, usize, usize)> = if parts == 1 {
        silhouette_part(faces, front, vert_count, total, 0, 1)
    } else {
        std::thread::scope(|sc| {
            let hs: Vec<_> = (0..parts).map(|k| sc.spawn(move || silhouette_part(faces, front, vert_count, total, k, parts))).collect();
            hs.into_iter().flat_map(|h| h.join().expect("silhouette thread")).collect()
        })
    };
    if parts > 1 {
        found.sort_unstable_by_key(|e| e.0);
    }
    found.into_iter().map(|(_, a, b)| (a, b)).collect()
}

/// The silhouette edges whose hash falls in part `part` of `parts`, with their first-met sequence number.
fn silhouette_part(faces: &[Vec<usize>], front: &[bool], vert_count: usize, total: usize, part: usize, parts: usize) -> Vec<(u64, usize, usize)> {
    // The table starts sized for a closed mesh (each edge met twice, so total / 2 / parts unique edges) and doubles
    // if an open mesh fills it past three quarters; zeroed memory is free until touched, so no fill pass.
    let mine = total / parts;
    let mut cap = (mine * 3 / 4 + 1024).next_power_of_two();
    loop {
        if let Some(r) = silhouette_try(faces, front, vert_count, part, parts, cap) {
            return r;
        }
        cap *= 2;
    }
}

fn silhouette_try(faces: &[Vec<usize>], front: &[bool], vert_count: usize, part: usize, parts: usize, cap: usize) -> Option<Vec<(u64, usize, usize)>> {
    // Flags: 1 touches a front face, 2 touches a back face, 4 seen once, 8 seen more than once.
    // Keys are stored as packed + 1 so that 0 means an empty slot.
    let mask = cap - 1;
    let limit = cap / 4 * 3;
    let mut keys: Vec<u64> = vec![0; cap];
    let mut flags: Vec<u8> = vec![0; cap];
    let mut order: Vec<(u32, u64)> = Vec::new();
    for (k, f) in faces.iter().enumerate() {
        if f.len() < 3 || f.iter().any(|v| *v >= vert_count) {
            continue;
        }
        let side = if front.get(k).copied().unwrap_or(false) { 1u8 } else { 2u8 };
        for j in 0..f.len() {
            let (a, b) = (f[j], f[if j + 1 == f.len() { 0 } else { j + 1 }]);
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            let key = ((lo as u64) << 32 | hi as u64) + 1;
            let h = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            // top 16 bits choose the part, bits 16.. the slot (no overlap below 2^32 slots)
            if (((h >> 48) * parts as u64) >> 16) as usize != part {
                continue;
            }
            let mut i = (h >> 16) as usize & mask;
            loop {
                let slot = keys[i];
                if slot == key {
                    flags[i] |= side | 8;
                    break;
                }
                if slot == 0 {
                    if order.len() >= limit {
                        return None;
                    }
                    keys[i] = key;
                    flags[i] = side | 4;
                    order.push((i as u32, (k as u64) << 8 | j as u64));
                    break;
                }
                i = (i + 1) & mask;
            }
        }
    }
    Some(
        order
            .into_iter()
            .filter(|&(i, _)| {
                let fl = flags[i as usize];
                (fl & 3 == 3) || (fl & 8 == 0 && fl & 1 != 0)
            })
            .map(|(i, sq)| {
                let key = keys[i as usize] - 1;
                (sq, (key >> 32) as usize, (key & 0xffff_ffff) as usize)
            })
            .collect(),
    )
}

/// The edge-to-faces adjacency of a mesh, built once, so the outline for a new camera costs one pass over a flat
/// array instead of hashing every edge again (`silhouette_edges` re-hashes 4 edges per quad on every call).
/// Valid for exactly the `faces` / `vert_count` it was built from: the caller keeps it under the mesh fingerprint.
pub struct SilhouetteTopo {
    /// One record per unique edge in the order `silhouette_edges` meets them: (low, high, first face, second face).
    /// The second face is `NONE` for an edge met once.
    edges: Vec<(u32, u32, u32, u32)>,
    /// Faces beyond the second on an edge (non-manifold): (edge index, face).
    extra: Vec<(u32, u32)>,
}

const NONE: u32 = u32::MAX;

impl SilhouetteTopo {
    /// `None` when the mesh is too big for 32-bit ids (use `silhouette_edges`, which has a fallback).
    pub fn build(faces: &[Vec<usize>], vert_count: usize) -> Option<SilhouetteTopo> {
        let total: usize = faces.iter().filter(|f| f.len() >= 3).map(|f| f.len()).sum();
        if vert_count >= 1 << 31 || faces.len() >= NONE as usize {
            return None;
        }
        let mut cap = (total * 3 / 4 + 1024).next_power_of_two();
        loop {
            if let Some(t) = Self::try_build(faces, vert_count, cap) {
                return Some(t);
            }
            cap *= 2;
        }
    }

    fn try_build(faces: &[Vec<usize>], vert_count: usize, cap: usize) -> Option<SilhouetteTopo> {
        let mask = cap - 1;
        let limit = cap / 4 * 3;
        let mut keys: Vec<u64> = vec![0; cap];
        let mut ix: Vec<u32> = vec![0; cap]; // slot -> edge index
        let mut edges: Vec<(u32, u32, u32, u32)> = Vec::new();
        let mut extra: Vec<(u32, u32)> = Vec::new();
        for (k, f) in faces.iter().enumerate() {
            if f.len() < 3 || f.iter().any(|v| *v >= vert_count) {
                continue;
            }
            for j in 0..f.len() {
                let (a, b) = (f[j], f[if j + 1 == f.len() { 0 } else { j + 1 }]);
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                let key = ((lo as u64) << 32 | hi as u64) + 1;
                let mut i = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 16) as usize & mask;
                loop {
                    let slot = keys[i];
                    if slot == key {
                        let e = ix[i] as usize;
                        if edges[e].3 == NONE {
                            edges[e].3 = k as u32;
                        } else {
                            extra.push((e as u32, k as u32));
                        }
                        break;
                    }
                    if slot == 0 {
                        if edges.len() >= limit {
                            return None;
                        }
                        keys[i] = key;
                        ix[i] = edges.len() as u32;
                        edges.push((lo as u32, hi as u32, k as u32, NONE));
                        break;
                    }
                    i = (i + 1) & mask;
                }
            }
        }
        Some(SilhouetteTopo { edges, extra })
    }

    /// Same result as `silhouette_edges(faces, front, vert_count)` for the mesh this was built from.
    pub fn edges(&self, front: &[bool]) -> Vec<(usize, usize)> {
        let side = |f: u32| if front.get(f as usize).copied().unwrap_or(false) { 1u8 } else { 2u8 };
        // Non-manifold edges (rare): faces past the second add their side to the edge.
        let mut more: Vec<u8> = Vec::new();
        if !self.extra.is_empty() {
            more = vec![0; self.edges.len()];
            for &(e, f) in &self.extra {
                more[e as usize] |= side(f);
            }
        }
        // One pass over the edge records, two random reads of `front` each: on a million-face mesh that is the
        // largest serial piece of an orbit frame, so it is split into runs over threads and the runs are joined in
        // order (same edges, same order).
        let run = |range: std::ops::Range<usize>| -> Vec<(usize, usize)> {
            let mut out = Vec::new();
            for i in range {
                let (lo, hi, fa, fb) = self.edges[i];
                let mut fl = side(fa);
                let once = fb == NONE && (more.is_empty() || more[i] == 0);
                if fb != NONE {
                    fl |= side(fb);
                }
                if !more.is_empty() {
                    fl |= more[i];
                }
                if (fl & 3 == 3) || (once && fl & 1 != 0) {
                    out.push((lo as usize, hi as usize));
                }
            }
            out
        };
        let n = self.edges.len();
        let threads = if n < 400_000 { 1 } else { std::thread::available_parallelism().map(|t| t.get()).unwrap_or(1).min(8) };
        if threads <= 1 {
            return run(0..n);
        }
        let per = n.div_ceil(threads);
        std::thread::scope(|sc| {
            let hs: Vec<_> = (0..threads)
                .map(|t| {
                    let run = &run;
                    sc.spawn(move || run((t * per).min(n)..((t + 1) * per).min(n)))
                })
                .collect();
            let mut out = Vec::new();
            for h in hs {
                out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
            }
            out
        })
    }
}

/// `silhouette_edges` with the adjacency cached across calls (per thread, 3 meshes, least recently used goes first).
/// The cache key is a fingerprint of the faces (points do not matter: the outline depends on `front`, not on
/// positions). A mesh is only given an adjacency the SECOND time the same faces come in, so a mesh that changes
/// every frame (a drag) never pays the build and costs the same as `silhouette_edges` plus one fingerprint.
/// Same result as `silhouette_edges`.
pub fn silhouette_edges_cached(faces: &[Vec<usize>], front: &[bool], vert_count: usize) -> Vec<(usize, usize)> {
    // Small meshes never use the cache: skip the fingerprint for them.
    let key = if faces.len() < 20_000 { 0 } else { faces_key(faces) };
    silhouette_edges_cached_keyed(faces, front, vert_count, key)
}

/// Fingerprint of a face list alone (what `silhouette_edges_cached_keyed` and the normals cache are keyed on).
pub fn faces_key(faces: &[Vec<usize>]) -> u64 {
    // A big list is hashed in fixed-size blocks (the same blocks on every machine) on several threads, and the block
    // hashes are folded in order. It is only a fingerprint: equal faces give the same value, a changed face a new one.
    const BLOCK: usize = 1 << 16;
    if faces.len() < 4 * BLOCK {
        return Fp::new().faces(faces).finish();
    }
    let parts = block_hashes(faces, BLOCK, |c| Fp::new().faces(c).finish());
    let mut h = Fp::new();
    h.usize(faces.len());
    for x in parts {
        h.u64(x);
    }
    h.finish()
}

/// Hashes each `block`-sized run of `items` with `f`, on several threads when there are many runs; the hashes come
/// back in block order.
fn block_hashes<T: Sync>(items: &[T], block: usize, f: impl Fn(&[T]) -> u64 + Sync) -> Vec<u64> {
    let blocks: Vec<&[T]> = items.chunks(block).collect();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8).min(blocks.len()).max(1);
    if threads == 1 {
        return blocks.iter().map(|b| f(*b)).collect();
    }
    let per = blocks.len().div_ceil(threads);
    std::thread::scope(|sc| {
        let hs: Vec<_> = blocks
            .chunks(per)
            .map(|group| {
                let f = &f;
                sc.spawn(move || group.iter().map(|b| f(*b)).collect::<Vec<u64>>())
            })
            .collect();
        let mut out = Vec::with_capacity(blocks.len());
        for h in hs {
            out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        out
    })
}

/// Fingerprint of a point list alone.
pub fn points_key(points: &[[f32; 3]]) -> u64 {
    // Same scheme as `faces_key`: fixed blocks, several threads, block hashes folded in order.
    const BLOCK: usize = 1 << 17;
    if points.len() < 4 * BLOCK {
        return Fp::new().points(points).finish();
    }
    let parts = block_hashes(points, BLOCK, |c| Fp::new().points(c).finish());
    let mut h = Fp::new();
    h.usize(points.len());
    for x in parts {
        h.u64(x);
    }
    h.finish()
}

/// `silhouette_edges_cached` with the face fingerprint (`faces_key(faces)`) already computed by the caller, so a
/// caller that also needs it for something else walks the faces once. `faces_key` is ignored below 20 000 faces.
pub fn silhouette_edges_cached_keyed(faces: &[Vec<usize>], front: &[bool], vert_count: usize, faces_key: u64) -> Vec<(usize, usize)> {
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Cache {
        topos: Vec<(u64, Rc<SilhouetteTopo>)>, // most recent first
        pending: u64,                          // fingerprint of the last mesh that missed
    }
    thread_local! {
        static CACHE: RefCell<Cache> = const { RefCell::new(Cache { topos: Vec::new(), pending: 0 }) };
    }
    // Small meshes: the plain path is already cheap and the fingerprint would be a visible share of it.
    if faces.len() < 20_000 {
        return silhouette_edges(faces, front, vert_count);
    }
    let key = Fp::new().u64(faces_key).usize(vert_count).finish();
    let hit = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let i = c.topos.iter().position(|(k, _)| *k == key)?;
        let e = c.topos.remove(i);
        let t = e.1.clone();
        c.topos.insert(0, e);
        Some(t)
    });
    if let Some(t) = hit {
        return t.edges(front);
    }
    let second_sight = CACHE.with(|c| std::mem::replace(&mut c.borrow_mut().pending, key) == key);
    if !second_sight {
        return silhouette_edges(faces, front, vert_count);
    }
    match SilhouetteTopo::build(faces, vert_count) {
        Some(t) => {
            let t = Rc::new(t);
            let out = t.edges(front);
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                c.topos.insert(0, (key, t));
                c.topos.truncate(3);
            });
            out
        }
        None => silhouette_edges(faces, front, vert_count),
    }
}

/// The plain hash-map version (used only for meshes too big for the packed key); same result.
fn silhouette_edges_slow(faces: &[Vec<usize>], front: &[bool], vert_count: usize) -> Vec<(usize, usize)> {
    let mut ix: FastMap<(usize, usize), usize> = FastMap::default();
    let mut keys: Vec<(usize, usize)> = Vec::new();
    let mut info: Vec<(bool, bool, u32)> = Vec::new();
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
    fn cached_matches_plain_and_follows_the_mesh() {
        // 150 x 150 quad grid (22 500 faces: over the cache threshold), then the same grid with one face flipped.
        let n = 150usize;
        let id = |i: usize, j: usize| i * (n + 1) + j;
        let mut faces: Vec<Vec<usize>> = (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).map(|(i, j)| vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)]).collect();
        let vc = (n + 1) * (n + 1);
        let front: Vec<bool> = (0..faces.len()).map(|k| (k / 7) % 3 != 0).collect();
        let plain = silhouette_edges(&faces, &front, vc);
        for _ in 0..4 {
            assert_eq!(silhouette_edges_cached(&faces, &front, vc), plain, "first, second (builds), later (hits)");
        }
        faces[10].reverse();
        faces[11] = vec![id(5, 5), id(5, 6), id(6, 6)];
        let plain2 = silhouette_edges(&faces, &front, vc);
        for _ in 0..3 {
            assert_eq!(silhouette_edges_cached(&faces, &front, vc), plain2, "changed faces must not reuse the old adjacency");
        }
        assert_eq!(silhouette_edges_cached(&faces[..100], &front[..100], vc), silhouette_edges(&faces[..100], &front[..100], vc));
    }

    #[test]
    fn topo_matches_silhouette_edges() {
        // A strip of quads, a fork (3 faces on one edge), a triangle, a degenerate face and an out-of-range one.
        let faces: Vec<Vec<usize>> = vec![
            vec![0, 1, 2, 3], vec![3, 2, 4, 5], vec![2, 4, 6], vec![2, 4, 7], vec![1, 2, 8, 9, 10], vec![0, 1], vec![0, 1, 99], vec![5, 4, 11, 12],
        ];
        let n = 13;
        for mask in 0..(1u32 << faces.len()) {
            let front: Vec<bool> = (0..faces.len()).map(|i| mask >> i & 1 == 1).collect();
            let topo = SilhouetteTopo::build(&faces, n).unwrap();
            assert_eq!(topo.edges(&front), silhouette_edges(&faces, &front, n), "mask {mask}");
        }
    }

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
    fn packed_table_matches_the_hash_map_version() {
        // a grid of quads with a hole, mixed triangles / n-gons, and a pseudo-random front flag
        for n in [40, 320] {
        let mut faces: Vec<Vec<usize>> = vec![];
        for y in 0..n {
            for x in 0..n {
                if (x, y) == (7, 9) {
                    continue;
                }
                let a = y * (n + 1) + x;
                faces.push(vec![a, a + 1, a + n + 2, a + n + 1]);
            }
        }
        faces.push(vec![0, 1, 2]);
        faces.push(vec![3, 4, 5, 6, 7]);
        let mut s = 12345u32;
        let front: Vec<bool> = faces
            .iter()
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                s >> 28 > 5
            })
            .collect();
        let vc = (n + 1) * (n + 1);
        let (f1, f2) = (silhouette_edges(&faces, &front, vc), silhouette_edges_slow(&faces, &front, vc));
        let (mut a, mut b) = (f1.clone(), f2.clone());
        a.sort();
        b.sort();
        assert_eq!(a, b, "{} vs {}", f1.len(), f2.len());
        assert_eq!(f1, f2);
        }
    }

    #[test]
    fn a_soup_of_loose_triangles_grows_the_table_and_still_matches() {
        // every edge unique: the table starts sized for a closed mesh and must double
        let faces: Vec<Vec<usize>> = (0..70_000).map(|i| vec![3 * i, 3 * i + 1, 3 * i + 2]).collect();
        let front: Vec<bool> = (0..faces.len()).map(|i| i % 3 != 0).collect();
        let vc = 210_000;
        assert_eq!(silhouette_edges(&faces, &front, vc), silhouette_edges_slow(&faces, &front, vc));
    }

    #[test]
    fn bad_faces_are_skipped() {
        let faces = vec![vec![0, 1], vec![0, 1, 9]];
        assert!(silhouette_edges(&faces, &[true, true], 3).is_empty());
    }
}

/// Swaps the red and blue byte of every 4-byte pixel in place (RGBA <-> BGRA). The GPU solid is read back as
/// premultiplied RGBA and gpui wants BGRA, so this runs over the whole viewport image on every redrawn frame
/// (about 4.6 M pixels at 2880 x 1620). One 32-bit operation per pixel instead of two byte moves, and the
/// buffer is split over up to 8 threads once it is large. The result is byte-for-byte the same as
/// `px.swap(0, 2)` for each pixel; a trailing partial pixel (not a multiple of 4 bytes) is left alone.
pub fn swap_rb(pixels: &mut [u8]) {
    fn run(p: &mut [u8]) {
        for px in p.chunks_exact_mut(4) {
            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            let r = (v & 0xFF00_FF00) | ((v >> 16) & 0xFF) | ((v & 0xFF) << 16);
            px.copy_from_slice(&r.to_le_bytes());
        }
    }
    const PARALLEL_BYTES: usize = 1 << 20;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if pixels.len() < PARALLEL_BYTES || threads < 2 {
        run(pixels);
        return;
    }
    // Chunks are a whole number of pixels, so no pixel is split between two threads.
    let chunk = pixels.len().div_ceil(threads).next_multiple_of(4);
    std::thread::scope(|s| {
        for part in pixels.chunks_mut(chunk) {
            s.spawn(move || run(part));
        }
    });
}

#[cfg(test)]
mod swap_rb_tests {
    use super::swap_rb;

    fn plain(p: &mut [u8]) {
        for px in p.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
    }

    #[test]
    fn swap_rb_matches_the_byte_swap_small_and_large() {
        // Small (single thread), exactly at the threshold, and large (threaded); one with a stray tail.
        for len in [0usize, 4, 40, 1000, (1 << 20) - 4, 1 << 20, (1 << 20) + 12, 3_000_003] {
            let src: Vec<u8> = (0..len).map(|i| (i as u32).wrapping_mul(2_654_435_761) as u8).collect();
            let (mut a, mut b) = (src.clone(), src);
            plain(&mut a);
            swap_rb(&mut b);
            assert_eq!(a, b, "len {len}");
        }
    }

    #[test]
    fn swap_rb_twice_is_the_identity() {
        let src: Vec<u8> = (0..(2 << 20)).map(|i| (i % 251) as u8).collect();
        let mut p = src.clone();
        swap_rb(&mut p);
        assert_ne!(p, src);
        swap_rb(&mut p);
        assert_eq!(p, src);
    }
}
