//! Dense test scenes shared by the headless benchmark and the in-app one (`SAGE_BENCH`).

/// Cube sphere with `n` segments per cube side: 6 n^2 welded quads, wound outward. Vertex ids are computed
/// (no hash map), so building a 10M polygon scene takes seconds.
pub fn cube_sphere(n: usize) -> (Vec<[f32; 3]>, Vec<Vec<usize>>) {
    let m = n + 1;
    let row = 2 * m + 2 * (n - 1); // points of one i-slice strictly inside 0 < i < n
    let id = |i: usize, j: usize, k: usize| -> usize {
        if i == 0 {
            j * m + k
        } else if i == n {
            m * m + j * m + k
        } else {
            let base = 2 * m * m + (i - 1) * row;
            if j == 0 {
                base + k
            } else if j == n {
                base + m + k
            } else {
                base + 2 * m + (j - 1) * 2 + (k == n) as usize
            }
        }
    };
    let total = 2 * m * m + (n - 1) * row;
    let mut pos: Vec<[f32; 3]> = vec![[0.0; 3]; total];
    let c = |a: usize| 2.0 * a as f32 / n as f32 - 1.0;
    for i in 0..m {
        for j in 0..m {
            for k in 0..m {
                if i != 0 && i != n && j != 0 && j != n && k != 0 && k != n {
                    continue;
                }
                let (x, y, z) = (c(i), c(j), c(k));
                let l = (x * x + y * y + z * z).sqrt();
                pos[id(i, j, k)] = [x / l, y / l, z / l];
            }
        }
    }
    let mut faces = Vec::with_capacity(6 * n * n);
    for axis in 0..3 {
        for side in 0..2 {
            let fixed = side * n;
            for a in 0..n {
                for b in 0..n {
                    let at = |u: usize, v: usize| match axis {
                        0 => id(fixed, u, v),
                        1 => id(u, fixed, v),
                        _ => id(u, v, fixed),
                    };
                    let mut f = vec![at(a, b), at(a + 1, b), at(a + 1, b + 1), at(a, b + 1)];
                    let (p0, p1, p2) = (pos[f[0]], pos[f[1]], pos[f[2]]);
                    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                    let e2 = [p2[0] - p1[0], p2[1] - p1[1], p2[2] - p1[2]];
                    let nrm = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    if nrm[0] * p0[0] + nrm[1] * p0[1] + nrm[2] * p0[2] < 0.0 {
                        f.reverse();
                    }
                    faces.push(f);
                }
            }
        }
    }
    (pos, faces)
}
