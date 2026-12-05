//! Proportional editing weights (O in Edit Mode): how far each unpicked point follows the picked ones.
//!
//! A point at distance `d` from the NEAREST picked point follows by `t * t * (3 - 2 * t)` with `t = 1 - d / radius`
//! clamped to 0..1 (smoothstep), and a point with no picked one within `radius` does not follow at all. The weights
//! depend only on where the points were when the move started, so they are worked out ONCE here and each mouse event
//! is `start + step * weight` for the points that follow. The first version looked every unpicked point up against
//! every picked one on every mouse event: with 100k picked that was 10^10 steps per event.
//!
//! The nearest picked point is found through a grid of cells `radius / 4` wide, searched outwards in shells of cells
//! and stopped as soon as no unsearched cell can hold a closer one (a dense selection ends after the first shell or
//! two; cells farther than `radius` are never looked at). A coarse grid (`radius` wide) first rules out the points
//! with no picked one anywhere near, so a sparse selection costs a few lookups per point.

use std::collections::HashMap;

type V3 = [f32; 3];

/// The smoothstep weight of a point whose nearest picked point is `dmin` away (0 = at it, `rad` or more = none).
fn falloff(dmin: f32, rad: f32) -> f32 {
    let t = (1.0 - dmin / rad).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Cells per `radius` along one axis of the fine grid.
const FINE: i64 = 4;

fn cell(p: V3, size: f32) -> (i64, i64, i64) {
    ((p[0] / size).floor() as i64, (p[1] / size).floor() as i64, (p[2] / size).floor() as i64)
}

/// A cheap hasher for cell keys (the default SipHash is most of the time of a lookup here).
#[derive(Default, Clone, Copy)]
struct CellHasher(u64);

impl std::hash::Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(5) ^ *b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_i64(&mut self, v: i64) {
        self.0 = (self.0.rotate_left(5) ^ v as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type Grid<V> = HashMap<(i64, i64, i64), V, std::hash::BuildHasherDefault<CellHasher>>;

/// `(point index, weight)` for every point that is NOT in `picked` and has a picked one within `radius` (weight > 0),
/// in ascending point order. `start` holds every point's position at the start of the move. `picked` may be in any
/// order. The weights are exactly what the brute-force rule gives (same distance, same formula).
pub fn proportional_weights(start: &[V3], picked: &[usize], radius: f32) -> Vec<(usize, f32)> {
    let rad = radius.max(1e-6);
    let h = rad / FINE as f32;
    let mut is_picked = vec![false; start.len()];
    for p in picked {
        if let Some(b) = is_picked.get_mut(*p) {
            *b = true;
        }
    }
    let mut fine: Grid<Vec<u32>> = Grid::default();
    let mut coarse: Grid<()> = Grid::default();
    for p in picked.iter().filter(|p| **p < start.len()) {
        fine.entry(cell(start[*p], h)).or_default().push(*p as u32);
        coarse.insert(cell(start[*p], rad), ());
    }
    let mut out = Vec::new();
    for (k, p) in start.iter().enumerate() {
        if is_picked[k] {
            continue;
        }
        // Rule out a point with no picked one in the 27 coarse cells around it (they cover everything within `rad`).
        let (qx, qy, qz) = cell(*p, rad);
        let near = (qx - 1..=qx + 1).any(|x| (qy - 1..=qy + 1).any(|y| (qz - 1..=qz + 1).any(|z| coarse.contains_key(&(x, y, z)))));
        if !near {
            continue;
        }
        let (cx, cy, cz) = cell(*p, h);
        let mut dmin = f32::MAX;
        // Shell `r` = the cells whose largest offset from the point's own cell is `r`; any point in it is at least
        // `(r - 1) * h` away, so once the best so far is that close the next shell cannot beat it.
        for r in 0..=FINE {
            if r > 0 && dmin <= (r - 1) as f32 * h {
                break;
            }
            for x in cx - r..=cx + r {
                for y in cy - r..=cy + r {
                    let edge = x == cx - r || x == cx + r || y == cy - r || y == cy + r;
                    // Inside the shell's edge in x and y only its two z faces belong to it.
                    let zs: &[i64] = if edge || r == 0 { &[] } else { &[-1, 1] };
                    let mut visit = |z: i64| {
                        if let Some(c) = fine.get(&(x, y, z)) {
                            for s in c {
                                let q = start[*s as usize];
                                let e = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
                                let d = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
                                if d < dmin {
                                    dmin = d;
                                }
                            }
                        }
                    };
                    if r == 0 {
                        visit(cz);
                    } else if edge {
                        for z in cz - r..=cz + r {
                            visit(z);
                        }
                    } else {
                        for dz in zs {
                            visit(cz + dz * r);
                        }
                    }
                }
            }
        }
        let w = falloff(dmin, rad);
        if w > 0.0 {
            out.push((k, w));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule as it was written before: every unpicked point against every picked one.
    fn brute(start: &[V3], picked: &[usize], rad: f32) -> Vec<(usize, f32)> {
        let rad = rad.max(1e-6);
        let mut out = vec![];
        for k in 0..start.len() {
            if picked.contains(&k) {
                continue;
            }
            let dmin = picked
                .iter()
                .map(|s| {
                    let e = [start[k][0] - start[*s][0], start[k][1] - start[*s][1], start[k][2] - start[*s][2]];
                    (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()
                })
                .fold(f32::MAX, f32::min);
            let w = falloff(dmin, rad);
            if w > 0.0 {
                out.push((k, w));
            }
        }
        out
    }

    fn scatter(n: usize, seed: u32) -> Vec<V3> {
        let mut s = seed;
        let mut next = move || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        (0..n).map(|_| [next() * 6.0 - 3.0, next() * 6.0 - 3.0, next() * 6.0 - 3.0]).collect()
    }

    #[test]
    fn matches_the_brute_force_rule_exactly() {
        for (n, every, rad) in [(500, 7, 1.5), (500, 40, 0.4), (300, 3, 5.0), (200, 1, 1.0), (400, 13, 0.05)] {
            let start = scatter(n, n as u32 + every as u32);
            let picked: Vec<usize> = (0..n).step_by(every).collect();
            assert_eq!(proportional_weights(&start, &picked, rad), brute(&start, &picked, rad), "n={n} every={every} rad={rad}");
        }
    }

    #[test]
    fn picked_order_and_negative_coordinates_do_not_matter() {
        let start = scatter(300, 9);
        let mut picked: Vec<usize> = (0..300).step_by(11).collect();
        let a = proportional_weights(&start, &picked, 1.2);
        picked.reverse();
        assert_eq!(a, proportional_weights(&start, &picked, 1.2));
        assert!(start.iter().any(|p| p[0] < 0.0), "the scatter covers negative coordinates");
    }

    #[test]
    fn nothing_picked_or_no_point_in_reach_gives_no_weights() {
        let start = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        assert!(proportional_weights(&start, &[], 2.0).is_empty());
        assert!(proportional_weights(&start, &[0], 2.0).is_empty());
        let near = proportional_weights(&start, &[0], 20.0);
        assert_eq!(near.len(), 1);
        assert_eq!(near[0].0, 1);
        assert!(near[0].1 > 0.0 && near[0].1 < 1.0);
    }

    #[test]
    fn picked_points_are_never_listed_and_bad_indices_are_ignored() {
        let start = scatter(50, 3);
        let w = proportional_weights(&start, &[0, 1, 99999], 3.0);
        assert!(w.iter().all(|(k, _)| *k != 0 && *k != 1));
    }
}
