use crate::prelude::*;

// ───────────────────────── clipping (kills edge-on spikes) ─────────────────────────
pub(crate) fn clip_seg(r: R4, a: [f32; 2], b: [f32; 2]) -> Option<[f32; 4]> {
    if ![a[0], a[1], b[0], b[1]].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (pp, qq) in [(-dx, a[0] - r[0]), (dx, r[0] + r[2] - a[0]), (-dy, a[1] - r[1]), (dy, r[1] + r[3] - a[1])] {
        if pp == 0.0 {
            if qq < 0.0 {
                return None;
            }
        } else {
            let t = qq / pp;
            if pp < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    Some([a[0] + dx * t0, a[1] + dy * t0, a[0] + dx * t1, a[1] + dy * t1])
}

pub(crate) fn clip_poly(r: R4, pts: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut cur: Vec<[f32; 2]> = pts.to_vec();
    for side in 0..4 {
        if cur.is_empty() {
            break;
        }
        let inside = |p: [f32; 2]| match side {
            0 => p[0] >= r[0],
            1 => p[0] <= r[0] + r[2],
            2 => p[1] >= r[1],
            _ => p[1] <= r[1] + r[3],
        };
        let cut = |a: [f32; 2], b: [f32; 2]| -> [f32; 2] {
            match side {
                0 => {
                    let t = (r[0] - a[0]) / (b[0] - a[0]);
                    [r[0], a[1] + (b[1] - a[1]) * t]
                }
                1 => {
                    let x = r[0] + r[2];
                    let t = (x - a[0]) / (b[0] - a[0]);
                    [x, a[1] + (b[1] - a[1]) * t]
                }
                2 => {
                    let t = (r[1] - a[1]) / (b[1] - a[1]);
                    [a[0] + (b[0] - a[0]) * t, r[1]]
                }
                _ => {
                    let y = r[1] + r[3];
                    let t = (y - a[1]) / (b[1] - a[1]);
                    [a[0] + (b[0] - a[0]) * t, y]
                }
            }
        };
        let n = cur.len();
        let mut out = vec![];
        for i in 0..n {
            let (a, b) = (cur[i], cur[(i + 1) % n]);
            let (ia, ib) = (inside(a), inside(b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                out.push(cut(a, b));
            }
        }
        cur = out;
    }
    cur
}
