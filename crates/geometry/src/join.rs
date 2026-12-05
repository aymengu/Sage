//! Join modifier, geometry half (headless, tested). Several meshes become ONE: the first part (the base) keeps its
//! points and numbering, every later part is appended after it, and with a **weld distance** the seam is made clean:
//! a point of a later part that lies within the distance of a point of an EARLIER part is merged into it, so the two
//! surfaces share points along the seam instead of just touching. Faces that collapse or repeat are dropped.
//!
//! Rules that keep the result clean (and the same every time):
//! - points of ONE part never merge with each other (only across parts), so a part's own detail is never collapsed;
//! - a point is merged into the nearest earlier point, and an earlier point takes at most one point of each part, so
//!   a face of a part can never collapse into a line;
//! - a face that repeats an earlier face (same points, any order) is dropped.
//!
//! Not done yet (see the README Handoff): a blend / bevel across the seam, and boolean-style cutting where parts
//! cross each other.

use std::collections::{BTreeMap, HashMap, HashSet};

type V3 = [f32; 3];

/// One input of [`join`]: points, faces (indices into those points) and the creases / loose edges of the part.
pub struct JoinPart<'a> {
    pub pos: &'a [V3],
    pub faces: &'a [Vec<usize>],
    pub creases: &'a BTreeMap<(usize, usize), f32>,
    pub loose: &'a std::collections::BTreeSet<(usize, usize)>,
}

/// What [`join`] made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Joined {
    pub pos: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    pub creases: BTreeMap<(usize, usize), f32>,
    pub loose: std::collections::BTreeSet<(usize, usize)>,
    /// Points that were merged into a point of an earlier part.
    pub welded: usize,
    /// Faces dropped because they collapsed or repeated another face.
    pub dropped: usize,
    /// Why part of the request was left out (for example a bevel that could not be made); empty when all went through.
    pub note: String,
}

fn dist2(a: V3, b: V3) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

/// Joins `parts` in order (the first is the base). `weld` <= 0 (or not finite) only appends the parts.
/// Faces with bad indices are skipped; the result never contains an index outside its points.
pub fn join(parts: &[JoinPart], weld: f32) -> Joined {
    let mut out = Joined::default();
    let weld = if weld.is_finite() && weld > 0.0 { weld } else { 0.0 };
    let w2 = weld * weld;
    // Grid of the points kept so far, cell = weld, so a point's partners are in its 27 neighbouring cells.
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    // Which part every kept point came from (a point only merges into an EARLIER part's point).
    let mut owner: Vec<usize> = vec![];
    let cell = |p: V3| -> [i64; 3] { [(p[0] / weld).floor() as i64, (p[1] / weld).floor() as i64, (p[2] / weld).floor() as i64] };

    for (pi, part) in parts.iter().enumerate() {
        let mut map: Vec<usize> = Vec::with_capacity(part.pos.len());
        let mut taken: HashSet<usize> = HashSet::new();
        let first_new = out.pos.len();
        for p in part.pos {
            let mut found: Option<usize> = None;
            if weld > 0.0 && pi > 0 && p.iter().all(|c| c.is_finite()) {
                let c = cell(*p);
                let mut best = w2;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let Some(list) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else { continue };
                            for &k in list {
                                if owner[k] >= pi || taken.contains(&k) {
                                    continue;
                                }
                                let d = dist2(out.pos[k], *p);
                                // Nearest wins; an exact tie goes to the lower number (the same every time).
                                if d <= best && found.is_none_or(|f| d < dist2(out.pos[f], *p) || k < f) {
                                    best = d;
                                    found = Some(k);
                                }
                            }
                        }
                    }
                }
            }
            match found {
                Some(k) => {
                    taken.insert(k);
                    out.welded += 1;
                    map.push(k);
                }
                None => {
                    map.push(out.pos.len());
                    out.pos.push(*p);
                    owner.push(pi);
                }
            }
        }
        // The new points of this part join the grid only now, so they never merge into their own part.
        if weld > 0.0 {
            for k in first_new..out.pos.len() {
                if out.pos[k].iter().all(|c| c.is_finite()) {
                    grid.entry(cell(out.pos[k])).or_default().push(k);
                }
            }
        }
        for f in part.faces {
            if f.len() < 3 || f.iter().any(|v| *v >= map.len()) {
                continue;
            }
            out.faces.push(f.iter().map(|v| map[*v]).collect());
        }
        for ((a, b), w) in part.creases {
            if let (Some(a), Some(b)) = (map.get(*a), map.get(*b)) {
                if a != b {
                    let e = (*a.min(b), *a.max(b));
                    let cur = out.creases.entry(e).or_insert(*w);
                    *cur = cur.max(*w);
                }
            }
        }
        for (a, b) in part.loose {
            if let (Some(a), Some(b)) = (map.get(*a), map.get(*b)) {
                if a != b {
                    out.loose.insert((*a.min(b), *a.max(b)));
                }
            }
        }
    }

    // Drop repeated faces (same points in any order). Merging one-to-one cannot collapse a face, but an exact copy of a
    // face of an earlier part can appear when two parts overlap exactly.
    let mut seen: HashSet<Vec<usize>> = HashSet::new();
    let before = out.faces.len();
    out.faces.retain(|f| {
        let mut key = f.clone();
        key.sort_unstable();
        let distinct = key.windows(2).all(|w| w[0] != w[1]);
        distinct && seen.insert(key)
    });
    out.dropped = before - out.faces.len();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn quad(x: f32, y: f32) -> (Vec<V3>, Vec<Vec<usize>>) {
        (vec![[x, y, 0.0], [x + 1.0, y, 0.0], [x + 1.0, y + 1.0, 0.0], [x, y + 1.0, 0.0]], vec![vec![0, 1, 2, 3]])
    }

    fn part<'a>(p: &'a (Vec<V3>, Vec<Vec<usize>>), e: &'a (BTreeMap<(usize, usize), f32>, BTreeSet<(usize, usize)>)) -> JoinPart<'a> {
        JoinPart { pos: &p.0, faces: &p.1, creases: &e.0, loose: &e.1 }
    }

    #[test]
    fn append_only_without_weld() {
        let (a, b) = (quad(0.0, 0.0), quad(1.0, 0.0));
        let e = Default::default();
        let j = join(&[part(&a, &e), part(&b, &e)], 0.0);
        assert_eq!((j.pos.len(), j.faces.len(), j.welded), (8, 2, 0));
        assert_eq!(j.faces[1], vec![4, 5, 6, 7]);
    }

    #[test]
    fn weld_shares_the_seam_points() {
        let (a, b) = (quad(0.0, 0.0), quad(1.001, 0.0));
        let e = Default::default();
        let j = join(&[part(&a, &e), part(&b, &e)], 0.01);
        assert_eq!(j.welded, 2);
        assert_eq!(j.pos.len(), 6);
        assert_eq!(j.faces.len(), 2);
        assert!(j.faces.iter().flatten().all(|v| *v < j.pos.len()));
        // The base keeps its numbers and its places.
        assert_eq!(&j.pos[..4], &a.0[..]);
        // Second quad: its left edge now uses the base's right edge points (1, 2).
        assert_eq!(j.faces[1][0], 1);
        assert_eq!(j.faces[1][3], 2);
    }

    #[test]
    fn too_far_apart_does_not_weld() {
        let (a, b) = (quad(0.0, 0.0), quad(1.5, 0.0));
        let e = Default::default();
        let j = join(&[part(&a, &e), part(&b, &e)], 0.1);
        assert_eq!((j.welded, j.pos.len()), (0, 8));
    }

    #[test]
    fn points_of_one_part_never_merge_together() {
        // Two points of part 2 sit within the distance of ONE base point: only the nearest merges, the face survives.
        let base = (vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]], vec![vec![0, 1, 2]]);
        let tgt = (vec![[0.001, 0.0, 0.0], [0.002, 0.0, 0.0], [0.0, 3.0, 0.0]], vec![vec![0, 1, 2]]);
        let e = Default::default();
        let j = join(&[part(&base, &e), part(&tgt, &e)], 0.01);
        assert_eq!(j.welded, 1);
        assert_eq!(j.faces.len(), 2);
        assert!(j.faces[1].iter().collect::<BTreeSet<_>>().len() == 3);
    }

    #[test]
    fn exact_copy_of_a_face_is_dropped() {
        let (a, b) = quad(0.0, 0.0).clone_pair();
        let e = Default::default();
        let j = join(&[part(&a, &e), part(&b, &e)], 0.01);
        assert_eq!((j.pos.len(), j.faces.len(), j.dropped), (4, 1, 1));
    }

    #[test]
    fn creases_and_loose_edges_follow_the_merge() {
        let (a, b) = (quad(0.0, 0.0), quad(1.0, 0.0));
        let ea: (BTreeMap<_, _>, BTreeSet<_>) = (BTreeMap::from([((1, 2), 0.5)]), BTreeSet::new());
        let eb: (BTreeMap<_, _>, BTreeSet<_>) = (BTreeMap::from([((0, 3), 1.0)]), BTreeSet::from([((0, 1))]));
        let j = join(&[part(&a, &ea), part(&b, &eb)], 0.01);
        // b's edge (0,3) is now the base's (1,2): the larger crease wins.
        assert_eq!(j.creases.get(&(1, 2)), Some(&1.0));
        assert!(j.loose.contains(&(1, 4)));
    }

    #[test]
    fn bad_input_is_survived() {
        let a = (vec![[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![vec![0, 1, 9], vec![0, 1, 2]]);
        let e = Default::default();
        let j = join(&[part(&a, &e), part(&a, &e)], f32::NAN);
        assert_eq!(j.pos.len(), 6);
        assert!(j.faces.iter().flatten().all(|v| *v < j.pos.len()));
        let j = join(&[], 0.1);
        assert!(j.pos.is_empty());
    }

    trait ClonePair {
        fn clone_pair(self) -> (Self, Self) where Self: Sized;
    }
    impl ClonePair for (Vec<V3>, Vec<Vec<usize>>) {
        fn clone_pair(self) -> (Self, Self) {
            (self.clone(), self)
        }
    }
}
