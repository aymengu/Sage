//! Which points and edges of an edit mesh are drawn and picked, when hiding is decided by depth alone (an occluder in
//! solid view, nothing at all in X-ray). The app used to walk every face corner on each camera move: a visibility test
//! per CORNER (about four per point on a quad mesh) and a fresh hash set of every edge. Neither is needed: a point's
//! visibility is tested once, and the edge list depends on the faces only, so it is built once and kept.

use crate::fast::FastSet;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Every edge of the faces once, in the order and direction a walk round the faces first meets it.
pub fn unique_face_edges(faces: &[Vec<usize>]) -> Vec<(u32, u32)> {
    let corners: usize = faces.iter().map(Vec::len).sum();
    let mut seen: FastSet<(u32, u32)> = FastSet::with_capacity_and_hasher(corners / 2 + 8, Default::default());
    let mut out = Vec::with_capacity(corners / 2 + 8);
    for f in faces {
        for j in 0..f.len() {
            let (a, b) = (f[j] as u32, f[(j + 1) % f.len()] as u32);
            if seen.insert((a.min(b), a.max(b))) {
                out.push((a, b));
            }
        }
    }
    out
}

/// [`unique_face_edges`] kept for the last two meshes of this thread, under the caller's fingerprint of the faces
/// (`fast::faces_key`).
pub fn unique_face_edges_cached(faces: &[Vec<usize>], faces_key: u64) -> Rc<Vec<(u32, u32)>> {
    type Entry = (u64, usize, Rc<Vec<(u32, u32)>>);
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<Entry>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(i) = c.iter().position(|e| e.0 == faces_key && e.1 == faces.len()) {
            let e = c.remove(i);
            c.insert(0, e);
        } else {
            c.insert(0, (faces_key, faces.len(), Rc::new(unique_face_edges(faces))));
            c.truncate(2);
        }
        c[0].2.clone()
    })
}

/// Splits `0..n` into one range per thread (one range below `PAR_MIN` items) and concatenates what `f` returns, in order.
fn ranges<T: Send>(n: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    const PAR_MIN: usize = 50_000;
    let threads = if n < PAR_MIN { 1 } else { std::thread::available_parallelism().map_or(1, |t| t.get()).min(8) };
    if threads <= 1 {
        return f(0..n);
    }
    let per = n.div_ceil(threads);
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|t| {
                let f = &f;
                s.spawn(move || f((t * per).min(n)..((t + 1) * per).min(n)))
            })
            .collect();
        let mut out = Vec::new();
        for h in hs {
            out.extend(h.join().expect("visibility thread"));
        }
        out
    })
}

/// The visible points (a flag per point) and visible edges. `point(k)` says whether point `k` is seen; `middle(a, b)`
/// whether the middle of edge `a`-`b` is (asked only when neither end is). Edges: those of the faces
/// (`unique_face_edges`), then the loose ones, each listed when an end or the middle is seen.
pub fn visible_topology(
    points: usize,
    face_edges: &[(u32, u32)],
    loose: &BTreeSet<(usize, usize)>,
    point: impl Fn(usize) -> bool + Sync,
    middle: impl Fn(usize, usize) -> bool + Sync,
) -> (Vec<bool>, Vec<(usize, usize)>) {
    let vis: Vec<bool> = ranges(points, |r| r.map(&point).collect());
    let seen = |a: usize, b: usize| vis[a] || vis[b] || middle(a, b);
    let mut edges: Vec<(usize, usize)> = ranges(face_edges.len(), |r| {
        face_edges[r]
            .iter()
            .map(|&(a, b)| (a as usize, b as usize))
            .filter(|&(a, b)| a < points && b < points && seen(a, b))
            .collect()
    });
    if !loose.is_empty() {
        let mut new = loose.clone();
        for &(a, b) in face_edges {
            new.remove(&((a.min(b)) as usize, (a.max(b)) as usize));
        }
        for &(a, b) in loose {
            if a < points && b < points && new.contains(&(a, b)) && seen(a, b) {
                edges.push((a, b));
            }
        }
    }
    (vis, edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app's old walk (with hiding by depth only), kept as the reference.
    fn reference(points: usize, faces: &[Vec<usize>], loose: &BTreeSet<(usize, usize)>, see: &dyn Fn(usize) -> bool, mid: &dyn Fn(usize, usize) -> bool) -> (Vec<bool>, Vec<(usize, usize)>) {
        let mut vis = vec![false; points];
        let mut seen: std::collections::HashSet<(usize, usize)> = Default::default();
        let mut edges = vec![];
        for f in faces {
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                if see(a) {
                    vis[a] = true;
                }
                if seen.insert((a.min(b), a.max(b))) && (see(a) || see(b) || mid(a, b)) {
                    edges.push((a, b));
                }
            }
        }
        for (a, b) in loose {
            if seen.insert((*a, *b)) && (see(*a) || see(*b) || mid(*a, *b)) {
                edges.push((*a, *b));
            }
        }
        let mut in_face = vec![false; points];
        faces.iter().flatten().for_each(|k| in_face[*k] = true);
        for k in 0..points {
            if !in_face[k] && see(k) {
                vis[k] = true;
            }
        }
        (vis, edges)
    }

    #[test]
    fn same_points_and_edges_as_the_old_walk() {
        // A small grid with lone points, and a big one that takes the threaded path.
        for n in [6usize, 260] {
            let at = |i: usize, j: usize| j * (n + 1) + i;
            let mut faces = vec![];
            for j in 0..n {
                for i in 0..n {
                    faces.push(vec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
            faces.push(vec![at(0, 0), at(2, 0), at(1, 1)]);
            let points = (n + 1) * (n + 1) + 4;
            let p = points - 4;
            // Loose edges: two real ones and one that is already a face edge.
            let loose = BTreeSet::from([(p, p + 1), (0, p + 2), (0, 1)]);
            for m in [2usize, 3, 7] {
                let see = move |k: usize| (k * 2654435761) % m == 0;
                let mid = move |a: usize, b: usize| (a + b) % 5 == 0;
                let want = reference(points, &faces, &loose, &see, &mid);
                let got = visible_topology(points, &unique_face_edges(&faces), &loose, see, mid);
                assert_eq!(got, want, "n {n} m {m}");
            }
        }
    }

    #[test]
    fn cached_edges_follow_the_faces() {
        let a = vec![vec![0, 1, 2]];
        let b = vec![vec![0, 2, 3]];
        let (ka, kb) = (crate::fast::faces_key(&a), crate::fast::faces_key(&b));
        assert_eq!(*unique_face_edges_cached(&a, ka), unique_face_edges(&a));
        assert_eq!(*unique_face_edges_cached(&b, kb), unique_face_edges(&b));
        assert_eq!(*unique_face_edges_cached(&a, ka), unique_face_edges(&a));
    }
}
