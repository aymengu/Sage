//! A tiny software depth buffer for the editor overlay: which parts of an edge or which points are hidden
//! behind solid faces. Pure maths, no UI or GPU.
//!
//! Values are **nearness** (bigger = closer to the eye) that is linear in screen space: `1 / z` for a
//! perspective view, `-z` for an orthographic one. Interpolating that linearly across a triangle is exact.

/// `f32::ceil` for screen coordinates: truncate through an integer convert, add one when something was cut off.
/// Same value as `ceil` (for |v| beyond the i32 range it calls `ceil`; `-0.0` vs `0.0` never matters to callers).
#[inline(always)]
fn ceil_fast(v: f32) -> f32 {
    if v.abs() < 2.0e9 {
        let t = (v as i32) as f32;
        if t < v { t + 1.0 } else { t }
    } else {
        v.ceil()
    }
}

/// What `DepthBuffer::probe_face` found out about one face.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FaceProbe {
    /// Fewer than 3 corners, a bad index, or a bounding box without a cell centre: nothing to draw.
    Skip,
    /// A corner is behind the near plane: the caller clips this face.
    Behind,
    /// Fill it.
    Draw,
}

pub struct DepthBuffer {
    x0: f32,
    y0: f32,
    cell: f32,
    w: usize,
    h: usize,
    d: Vec<f32>,
    /// Per cell: how fast the winning triangle's nearness changes across one cell (`|dn/dx| + |dn/dy|`).
    slope: Vec<f32>,
}

impl DepthBuffer {
    /// A buffer for the screen rectangle `x0, y0, w, h` (in the caller's units), one cell per `cell` units.
    pub fn new(x0: f32, y0: f32, w: f32, h: f32, cell: f32) -> Self {
        let cell = if cell.is_finite() && cell > 0.0 { cell } else { 1.0 };
        let (cw, ch) = (((w / cell).ceil().max(1.0)) as usize, ((h / cell).ceil().max(1.0)) as usize);
        let (cw, ch) = (cw.min(4096), ch.min(4096));
        Self { x0, y0, cell, w: cw, h: ch, d: vec![f32::NEG_INFINITY; cw * ch], slope: vec![0.0; cw * ch] }
    }

    /// Draws one triangle; each corner is `[x, y, nearness]`. Corners outside the rectangle are fine.
    pub fn triangle(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3]) {
        if [a, b, c].iter().any(|p| p.iter().any(|v| !v.is_finite())) {
            return;
        }
        let to = |p: [f32; 3]| [(p[0] - self.x0) / self.cell, (p[1] - self.y0) / self.cell, p[2]];
        let (a, b, c) = (to(a), to(b), to(c));
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-9 {
            return;
        }
        // `x.max(0.0) as usize` truncates, which is `floor` for x >= 0 and 0 below: the same cell as
        // `x.floor().max(0.0) as usize` without a libm call per bound (#159).
        // A triangle smaller than a cell usually holds no cell centre (cell `k` is sampled at `k + 0.5`), and then it
        // writes nothing: skip its setup. The margin is wider than the `eps` tolerance below can reach (a corner
        // weight of -1e-4 is at most ~3e-4 diagonals outside), so only triangles that never wrote are dropped (#159).
        let (lo_x, hi_x) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
        let (lo_y, hi_y) = (a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]));
        let m = 1e-3 * ((hi_x - lo_x) + (hi_y - lo_y)) + 1e-5;
        if ceil_fast(lo_x - 0.5 - m) + ceil_fast(0.5 - m - hi_x) > 0.0 || ceil_fast(lo_y - 0.5 - m) + ceil_fast(0.5 - m - hi_y) > 0.0 {
            return;
        }
        let min_x = a[0].min(b[0]).min(c[0]).max(0.0) as usize;
        let max_x = (ceil_fast(a[0].max(b[0]).max(c[0])).min(self.w as f32 - 1.0)).max(-1.0);
        let min_y = a[1].min(b[1]).min(c[1]).max(0.0) as usize;
        let max_y = (ceil_fast(a[1].max(b[1]).max(c[1])).min(self.h as f32 - 1.0)).max(-1.0);
        if max_x < 0.0 || max_y < 0.0 {
            return;
        }
        let (max_x, max_y) = (max_x as usize, max_y as usize);
        let inv = 1.0 / area;
        let eps = -1e-4;
        // The plane's tilt: a steep (grazing) face changes depth a lot inside one cell, so a point that sits
        // exactly on it can read as "behind" the cell centre's depth. `visible` forgives that much.
        let gx = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) * inv;
        let gy = ((c[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (c[0] - a[0])) * inv;
        let tilt = gx.abs() + gy.abs();
        let tilt = if tilt.is_finite() { tilt } else { 0.0 };
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv;
                let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 >= eps && w1 >= eps && w2 >= eps {
                    let n = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let k = y * self.w + x;
                    if n > self.d[k] {
                        self.d[k] = n;
                        self.slope[k] = tilt;
                    }
                }
            }
        }
    }

    /// True when the screen bounding box of `corners` (`[x, y, nearness]`) holds no cell centre, so NO triangle made
    /// from these corners can write a cell: the same conservative test `triangle` makes per triangle, done once per
    /// face. A triangle's box lies inside the face's box and its margin is no wider, so whenever this says "skip",
    /// `triangle` would have skipped every triangle of the face too (#160).
    #[cfg(test)]
    #[inline]
    fn misses_every_centre(&self, corners: impl Iterator<Item = [f32; 3]>) -> bool {
        let (mut lo_x, mut hi_x, mut lo_y, mut hi_y) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for p in corners {
            let (x, y) = ((p[0] - self.x0) / self.cell, (p[1] - self.y0) / self.cell);
            lo_x = lo_x.min(x);
            hi_x = hi_x.max(x);
            lo_y = lo_y.min(y);
            hi_y = hi_y.max(y);
        }
        let m = 1e-3 * ((hi_x - lo_x) + (hi_y - lo_y)) + 1e-5;
        if !m.is_finite() {
            return false; // let `triangle` judge odd input exactly as before
        }
        ceil_fast(lo_x - 0.5 - m) + ceil_fast(0.5 - m - hi_x) > 0.0 || ceil_fast(lo_y - 0.5 - m) + ceil_fast(0.5 - m - hi_y) > 0.0
    }

    /// The checks `fill_range` made face by face, in ONE pass over the corners: too few corners / index out of
    /// range -> `Skip`; a corner behind the near plane (NaN x) -> `Behind`; no cell centre in the box
    /// (`misses_every_centre`, same arithmetic in the same order) -> `Skip`; otherwise `Draw`.
    #[inline]
    fn probe_face(&self, sv: &[[f32; 3]], f: &[usize]) -> FaceProbe {
        if f.len() < 3 {
            return FaceProbe::Skip;
        }
        let (mut lo_x, mut hi_x, mut lo_y, mut hi_y) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        let (mut bad, mut behind) = (false, false);
        for &k in f {
            let Some(p) = sv.get(k) else {
                bad = true;
                continue;
            };
            behind |= p[0].is_nan();
            let (x, y) = ((p[0] - self.x0) / self.cell, (p[1] - self.y0) / self.cell);
            lo_x = lo_x.min(x);
            hi_x = hi_x.max(x);
            lo_y = lo_y.min(y);
            hi_y = hi_y.max(y);
        }
        if bad {
            return FaceProbe::Skip;
        }
        if behind {
            return FaceProbe::Behind;
        }
        let m = 1e-3 * ((hi_x - lo_x) + (hi_y - lo_y)) + 1e-5;
        if m.is_finite()
            && (ceil_fast(lo_x - 0.5 - m) + ceil_fast(0.5 - m - hi_x) > 0.0 || ceil_fast(lo_y - 0.5 - m) + ceil_fast(0.5 - m - hi_y) > 0.0)
        {
            return FaceProbe::Skip;
        }
        FaceProbe::Draw
    }

    /// A buffer made from nearness values rendered elsewhere (the GPU's depth buffer): `near` holds `w * h` values,
    /// row-major, one per cell, `-inf` where nothing was drawn. Cell `(i, j)` covers the same screen square as in a
    /// buffer made by [`DepthBuffer::new`] with the same `x0, y0, cell`. The tilt (`slope`) the CPU fill gets from each
    /// triangle's plane is taken from the neighbours: per axis the SMALLER of the two one-sided differences, so a
    /// silhouette (one side far away) does not look like a steep face. Returns `None` when `near` is the wrong size.
    pub fn from_nearness(x0: f32, y0: f32, cell: f32, w: usize, h: usize, near: Vec<f32>) -> Option<Self> {
        if w == 0 || h == 0 || near.len() != w * h {
            return None;
        }
        let mut slope = vec![0.0_f32; w * h];
        let at = |x: usize, y: usize| near[y * w + x];
        let step = |a: f32, b: f32| if a.is_finite() && b.is_finite() { (a - b).abs() } else { f32::INFINITY };
        let axis = |lo: Option<f32>, hi: Option<f32>| match (lo, hi) {
            (Some(l), Some(h)) => l.min(h),
            (Some(v), None) | (None, Some(v)) => v,
            (None, None) => 0.0,
        };
        for y in 0..h {
            for x in 0..w {
                let c = at(x, y);
                if !c.is_finite() {
                    continue;
                }
                let side = |d: f32| if d.is_finite() { Some(d) } else { None };
                let gx = axis(
                    if x > 0 { side(step(c, at(x - 1, y))) } else { None },
                    if x + 1 < w { side(step(c, at(x + 1, y))) } else { None },
                );
                let gy = axis(
                    if y > 0 { side(step(c, at(x, y - 1))) } else { None },
                    if y + 1 < h { side(step(c, at(x, y + 1))) } else { None },
                );
                slope[y * w + x] = gx + gy;
            }
        }
        let cell = if cell.is_finite() && cell > 0.0 { cell } else { 1.0 };
        Some(Self { x0, y0, cell, w, h, d: near, slope })
    }

    /// Cells across and down.
    pub fn cells(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    /// An empty buffer with the same rectangle and cell size.
    pub fn like(&self) -> Self {
        Self { x0: self.x0, y0: self.y0, cell: self.cell, w: self.w, h: self.h, d: vec![f32::NEG_INFINITY; self.d.len()], slope: vec![0.0; self.d.len()] }
    }

    /// Keeps, per cell, the nearer of the two buffers (`other` loses ties, like a later triangle does). Both must be
    /// the same size.
    pub fn merge(&mut self, other: &DepthBuffer) {
        debug_assert_eq!(self.d.len(), other.d.len());
        for k in 0..self.d.len() {
            if other.d[k] > self.d[k] {
                self.d[k] = other.d[k];
                self.slope[k] = other.slope[k];
            }
        }
    }

    /// `merge` of each of `others` in turn, split by bands of cells over threads: every cell still meets the buffers
    /// in the same order (so ties go the same way), only different bands are worked on at once.
    pub fn merge_all(&mut self, others: &[DepthBuffer]) {
        let n = self.d.len();
        debug_assert!(others.iter().all(|o| o.d.len() == n));
        let merge_band = |d: &mut [f32], sl: &mut [f32], from: usize| {
            for o in others {
                let (od, os) = (&o.d[from..from + d.len()], &o.slope[from..from + d.len()]);
                for k in 0..d.len() {
                    if od[k] > d[k] {
                        d[k] = od[k];
                        sl[k] = os[k];
                    }
                }
            }
        };
        let threads = if n < 200_000 || others.len() < 2 { 1 } else { std::thread::available_parallelism().map(|t| t.get()).unwrap_or(1).min(8) };
        if threads <= 1 {
            merge_band(&mut self.d, &mut self.slope, 0);
            return;
        }
        let per = n.div_ceil(threads);
        std::thread::scope(|sc| {
            for (i, (d, sl)) in self.d.chunks_mut(per).zip(self.slope.chunks_mut(per)).enumerate() {
                let merge_band = &merge_band;
                sc.spawn(move || merge_band(d, sl, i * per));
            }
        });
    }

    /// The nearest nearness drawn at the screen point (`NEG_INFINITY` when nothing is, or outside).
    pub fn nearness_at(&self, x: f32, y: f32) -> f32 {
        let (cx, cy) = (((x - self.x0) / self.cell).floor(), ((y - self.y0) / self.cell).floor());
        if cx < 0.0 || cy < 0.0 || cx >= self.w as f32 || cy >= self.h as f32 {
            return f32::NEG_INFINITY;
        }
        self.d[cy as usize * self.w + cx as usize]
    }

    /// True when a point with nearness `n` at the screen point is not hidden: nothing nearer than
    /// `n + bias` (plus the slope allowance) was drawn there. The bias keeps an edge from hiding behind the
    /// faces it belongs to; the slope allowance (one cell of the face's tilt, at most 3 % of `n`) keeps an
    /// edge on a steep face from flickering in and out while the view turns.
    pub fn visible(&self, x: f32, y: f32, n: f32, bias: f32) -> bool {
        let (cx, cy) = (((x - self.x0) / self.cell).floor(), ((y - self.y0) / self.cell).floor());
        if cx < 0.0 || cy < 0.0 || cx >= self.w as f32 || cy >= self.h as f32 {
            return true;
        }
        let k = cy as usize * self.w + cx as usize;
        let allow = self.slope[k].min(n.abs() * 0.03);
        n + bias + allow >= self.d[k]
    }
}

/// Draws every face whose corners are all in front of the camera into `buf`. `sv[i]` is vertex `i` already projected,
/// `[screen x, screen y, nearness]`, with a NaN x for a vertex that is behind the near plane. Projecting each vertex
/// ONCE (not once per face corner) and filling bands of faces on several threads is what makes a million-face frame
/// cheap. Returns the indices of the faces it did not draw because a corner is behind the near plane; the caller clips
/// those. Faces that are not convex on screen are triangulated.
pub fn fill_projected(buf: &mut DepthBuffer, sv: &[[f32; 3]], faces: &[Vec<usize>]) -> Vec<usize> {
    const PAR_MIN: usize = 20_000;
    let threads = if faces.len() < PAR_MIN {
        1
    } else {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8)
    };
    if threads <= 1 {
        return fill_range(buf, sv, faces, 0);
    }
    let per = faces.len().div_ceil(threads);
    let mut parts: Vec<(DepthBuffer, Vec<usize>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = faces
            .chunks(per)
            .enumerate()
            .map(|(i, chunk)| {
                let mut b = buf.like();
                sc.spawn(move || {
                    let skipped = fill_range(&mut b, sv, chunk, i * per);
                    (b, skipped)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().expect("fill thread")).collect()
    });
    let mut skipped = vec![];
    let mut bufs: Vec<DepthBuffer> = Vec::with_capacity(parts.len());
    for (b, s) in parts.drain(..) {
        bufs.push(b);
        skipped.extend(s);
    }
    buf.merge_all(&bufs);
    skipped
}

fn fill_range(buf: &mut DepthBuffer, sv: &[[f32; 3]], faces: &[Vec<usize>], first: usize) -> Vec<usize> {
    let mut skipped = vec![];
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(8);
    for (j, f) in faces.iter().enumerate() {
        // One walk over the face's corners does the index check, the behind-the-near-plane check and the
        // bounding-box reject (#160) that used to be three walks, each gathering the same `sv` entries (#168b).
        match buf.probe_face(sv, f) {
            FaceProbe::Skip => continue,
            FaceProbe::Behind => {
                skipped.push(first + j);
                continue;
            }
            FaceProbe::Draw => {}
        }
        if f.len() == 3 {
            buf.triangle(sv[f[0]], sv[f[1]], sv[f[2]]);
            continue;
        }
        pts.clear();
        pts.extend(f.iter().map(|k| [sv[*k][0], sv[*k][1]]));
        if crate::polygon2d::is_convex(&pts) {
            for i in 1..f.len() - 1 {
                buf.triangle(sv[f[0]], sv[f[i]], sv[f[i + 1]]);
            }
        } else {
            for t in crate::polygon2d::triangulate(&pts) {
                buf.triangle(sv[f[t[0]]], sv[f[t[1]]], sv[f[t[2]]]);
            }
        }
    }
    skipped
}

/// Turns per-sample visibility along an edge into the index ranges to draw. A single hidden sample between
/// two visible ones is depth noise and is bridged; a lone visible sample is a speck and is dropped (unless
/// the edge is only a few samples long). Ranges are inclusive `(first, last)` sample indices.
pub fn visible_runs(vis: &[bool]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for_visible_runs(vis, |a, b| out.push((a, b)));
    out
}

/// Same as [`visible_runs`] but hands each range to `f` instead of building a list, so a frame that tests
/// hundreds of thousands of edges allocates nothing per edge.
pub fn for_visible_runs(vis: &[bool], mut f: impl FnMut(usize, usize)) {
    let n = vis.len();
    // A hidden sample with a visible sample on both sides counts as visible (bridged).
    let on = |i: usize| vis[i] || (i > 0 && i + 1 < n && vis[i - 1] && vis[i + 1]);
    let mut start: Option<usize> = None;
    for i in 0..=n {
        match (i < n && on(i), start) {
            (true, None) => start = Some(i),
            (false, Some(j)) => {
                if !(n > 4 && i - 1 <= j) {
                    f(j, i - 1);
                }
                start = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_all_equals_merging_one_by_one() {
        // 600 x 600 cells (above the threading limit), four buffers with overlapping triangles and tied depths.
        let base = DepthBuffer::new(0.0, 0.0, 600.0, 600.0, 1.0);
        let mut bufs = vec![];
        for k in 0..4 {
            let mut b = base.like();
            let o = k as f32 * 37.0;
            b.triangle([o, 10.0, 0.5], [o + 400.0, 20.0, 0.5], [o + 100.0, 590.0, 0.25 * (k % 2) as f32 + 0.25]);
            b.triangle([5.0, o, 0.3], [595.0, o + 50.0, 0.6], [300.0, 580.0, 0.4]);
            bufs.push(b);
        }
        let mut one = base.like();
        for b in &bufs {
            one.merge(b);
        }
        let mut all = base.like();
        all.merge_all(&bufs);
        assert!(one.d == all.d && one.slope == all.slope);
        assert!(all.d.iter().any(|v| v.is_finite()));
    }

    #[test]
    fn threaded_fill_equals_the_single_thread_fill() {
        // 150 x 150 overlapping quads (22 500 faces, above the threading limit) at pseudo-random depths, plus a
        // triangle, a concave quad and a face with a corner behind the camera (NaN).
        let n = 150;
        let mut sv: Vec<[f32; 3]> = vec![];
        let mut s = 99u32;
        let mut rnd = || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        for y in 0..=n {
            for x in 0..=n {
                sv.push([x as f32 * 0.6 + rnd() * 2.0, y as f32 * 0.6 + rnd() * 2.0, 0.1 + rnd()]);
            }
        }
        let mut faces: Vec<Vec<usize>> = vec![];
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                faces.push(vec![a, a + 1, a + n + 2, a + n + 1]);
            }
        }
        faces.push(vec![0, 1, 2]);
        sv.push([f32::NAN, 0.0, 0.0]);
        faces.push(vec![0, 1, sv.len() - 1]);
        let mut a = DepthBuffer::new(0.0, 0.0, 100.0, 100.0, 1.0);
        let mut b = a.like();
        let sa = fill_projected(&mut a, &sv, &faces);
        let sb = fill_range(&mut b, &sv, &faces, 0);
        assert_eq!(sa, sb);
        assert_eq!(sa, vec![faces.len() - 1]);
        assert_eq!(a.d, b.d);
        assert_eq!(a.slope, b.slope);
    }

    fn big_tri(n: f32) -> ([f32; 3], [f32; 3], [f32; 3]) {
        ([0.0, 0.0, n], [100.0, 0.0, n], [0.0, 100.0, n])
    }

    #[test]
    fn a_near_triangle_hides_a_far_point_and_not_a_nearer_one() {
        let mut b = DepthBuffer::new(0.0, 0.0, 100.0, 100.0, 1.0);
        let (p, q, r) = big_tri(1.0);
        b.triangle(p, q, r);
        assert!(!b.visible(20.0, 20.0, 0.5, 0.01), "farther point is hidden");
        assert!(b.visible(20.0, 20.0, 2.0, 0.01), "nearer point shows");
        assert!(b.visible(20.0, 20.0, 0.995, 0.01), "bias lets a point on the face itself show");
    }

    #[test]
    fn a_point_on_a_steep_face_is_not_hidden_by_the_cell_centre_depth() {
        // Nearness rises 0.2 per cell along x: half a cell away from the centre the plane is 0.1 off.
        let mut b = DepthBuffer::new(0.0, 0.0, 100.0, 100.0, 1.0);
        b.triangle([0.0, 0.0, 0.0], [100.0, 0.0, 20.0], [0.0, 100.0, 0.0]);
        let n_on_plane = 0.2 * 40.9; // the plane at x = 40.9 (cell centre is 40.5)
        assert!(b.visible(40.9, 10.0, n_on_plane - 0.1, 0.001), "an edge lying on the steep face shows");
        assert!(!b.visible(40.9, 10.0, n_on_plane - 3.0, 0.001), "far behind it is still hidden");
    }

    #[test]
    fn single_gaps_are_bridged_and_specks_dropped() {
        let t = true;
        let f = false;
        assert_eq!(visible_runs(&[t, t, f, t, t, t]), vec![(0, 5)]);
        assert_eq!(visible_runs(&[f, f, t, f, f, f, t, t, t]), vec![(6, 8)]);
        assert_eq!(visible_runs(&[t, t, f, f, t, t]), vec![(0, 1), (4, 5)]);
        // A very short edge keeps its single visible sample.
        assert_eq!(visible_runs(&[f, t]), vec![(1, 1)]);
        assert!(visible_runs(&[]).is_empty());
        assert!(visible_runs(&[f, f, f]).is_empty());
    }

    /// The first (allocating) version, kept as the reference the walker must agree with.
    fn reference_runs(vis: &[bool]) -> Vec<(usize, usize)> {
        let n = vis.len();
        let mut v = vis.to_vec();
        for i in 1..n.saturating_sub(1) {
            if !vis[i] && vis[i - 1] && vis[i + 1] {
                v[i] = true;
            }
        }
        let mut out = vec![];
        let mut start: Option<usize> = None;
        for i in 0..=n {
            match (i < n && v[i], start) {
                (true, None) => start = Some(i),
                (false, Some(j)) => {
                    out.push((j, i - 1));
                    start = None;
                }
                _ => {}
            }
        }
        if n > 4 {
            out.retain(|(a, b)| b > a);
        }
        out
    }

    #[test]
    fn the_run_walker_agrees_with_the_list_version_on_every_pattern() {
        for n in 0..=12usize {
            for bits in 0u32..(1 << n) {
                let vis: Vec<bool> = (0..n).map(|i| bits >> i & 1 == 1).collect();
                assert_eq!(visible_runs(&vis), reference_runs(&vis), "pattern {vis:?}");
            }
        }
    }

    #[test]
    fn empty_cells_and_the_outside_never_hide() {
        let mut b = DepthBuffer::new(0.0, 0.0, 100.0, 100.0, 1.0);
        let (p, q, r) = big_tri(1.0);
        b.triangle(p, q, r);
        assert!(b.visible(90.0, 90.0, 0.0, 0.0), "outside the triangle");
        assert!(b.visible(-50.0, 500.0, -9.0, 0.0), "outside the buffer");
    }

    #[test]
    fn nearness_is_interpolated_across_the_triangle() {
        let mut b = DepthBuffer::new(0.0, 0.0, 100.0, 100.0, 1.0);
        b.triangle([0.0, 0.0, 0.0], [100.0, 0.0, 1.0], [0.0, 100.0, 0.0]);
        let n = b.nearness_at(50.5, 10.5);
        assert!((n - 0.505).abs() < 0.02, "{n}");
    }

    #[test]
    fn either_winding_draws_and_junk_is_ignored() {
        let mut b = DepthBuffer::new(0.0, 0.0, 10.0, 10.0, 1.0);
        b.triangle([0.0, 0.0, 1.0], [0.0, 10.0, 1.0], [10.0, 0.0, 1.0]);
        assert_eq!(b.nearness_at(2.0, 2.0), 1.0);
        b.triangle([f32::NAN, 0.0, 1.0], [1.0, 1.0, 1.0], [2.0, 0.0, 1.0]);
        b.triangle([0.0, 0.0, 1.0], [5.0, 5.0, 1.0], [10.0, 10.0, 1.0]); // zero area
        b.triangle([-1e9, -1e9, 1.0], [-1e9, -2e9, 1.0], [-2e9, -1e9, 1.0]); // far outside
    }

    /// A column on a plate seen from the front and above through a pinhole camera: the plate behind the
    /// column and the column's own hidden walls must be hidden, everything else (the faces' own points,
    /// the plate in front) must show. This is the "edges behind solid mesh" case from the editor.
    #[test]
    fn a_column_hides_the_plate_behind_it_but_not_itself() {
        type V = [f32; 3];
        let sub = |a: V, b: V| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let cross = |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let norm = |a: V| {
            let l = dot(a, a).sqrt();
            [a[0] / l, a[1] / l, a[2] / l]
        };
        let eye: V = [0.0, -8.0, 5.0];
        let f = norm(sub([0.0, 0.0, 0.0], eye));
        let r = norm(cross(f, [0.0, 0.0, 1.0]));
        let u = cross(r, f);
        // Returns (x, y, nearness) on a 400 x 400 screen with the eye in the middle.
        let project = |p: V| -> [f32; 3] {
            let d = sub(p, eye);
            let (x, y, z) = (dot(d, r), dot(d, u), dot(d, f));
            [200.0 + x / z * 300.0, 200.0 - y / z * 300.0, 1.0 / z]
        };
        let mut b = DepthBuffer::new(0.0, 0.0, 400.0, 400.0, 1.0);
        let mut quad = |q: [V; 4]| {
            let p: Vec<[f32; 3]> = q.iter().map(|v| project(*v)).collect();
            b.triangle(p[0], p[1], p[2]);
            b.triangle(p[0], p[2], p[3]);
        };
        quad([[-3.0, -3.0, 0.0], [3.0, -3.0, 0.0], [3.0, 3.0, 0.0], [-3.0, 3.0, 0.0]]); // plate top
        quad([[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, -1.0, 2.0], [-1.0, -1.0, 2.0]]); // column front
        quad([[-1.0, -1.0, 2.0], [1.0, -1.0, 2.0], [1.0, 1.0, 2.0], [-1.0, 1.0, 2.0]]); // column top
        let vis = |p: V| {
            let q = project(p);
            b.visible(q[0], q[1], q[2], q[2].abs() * 0.004)
        };
        assert!(vis([0.0, -3.0, 0.0]), "plate in front of the column");
        assert!(!vis([0.0, 1.5, 0.0]), "plate behind the column is hidden by it");
        assert!(!vis([0.0, 1.0, 0.0]), "the column's back foot is hidden");
        assert!(vis([0.0, -1.0, 1.0]), "a point on the column's front wall shows");
        assert!(vis([0.5, 0.0, 2.0]), "a point on the column's top shows");
        assert!(vis([1.0, -1.0, 2.0]), "the column's top front corner shows");
        assert!(vis([2.0, 0.0, 0.0]), "plate beside the column shows");
    }

    /// The original `triangle` (before #159), kept verbatim as the reference for the equivalence test below.
    fn triangle_reference(buf: &mut DepthBuffer, a: [f32; 3], b: [f32; 3], c: [f32; 3]) {
        if [a, b, c].iter().any(|p| p.iter().any(|v| !v.is_finite())) {
            return;
        }
        let to = |p: [f32; 3]| [(p[0] - buf.x0) / buf.cell, (p[1] - buf.y0) / buf.cell, p[2]];
        let (a, b, c) = (to(a), to(b), to(c));
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-9 {
            return;
        }
        let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let max_x = (a[0].max(b[0]).max(c[0]).ceil().min(buf.w as f32 - 1.0)).max(-1.0);
        let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
        let max_y = (a[1].max(b[1]).max(c[1]).ceil().min(buf.h as f32 - 1.0)).max(-1.0);
        if max_x < 0.0 || max_y < 0.0 {
            return;
        }
        let (max_x, max_y) = (max_x as usize, max_y as usize);
        let inv = 1.0 / area;
        let eps = -1e-4;
        let gx = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) * inv;
        let gy = ((c[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (c[0] - a[0])) * inv;
        let tilt = gx.abs() + gy.abs();
        let tilt = if tilt.is_finite() { tilt } else { 0.0 };
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv;
                let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 >= eps && w1 >= eps && w2 >= eps {
                    let n = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let k = y * buf.w + x;
                    if n > buf.d[k] {
                        buf.d[k] = n;
                        buf.slope[k] = tilt;
                    }
                }
            }
        }
    }

    /// #159: the faster `triangle` writes exactly the same depth and slope cells as the original, on random triangles of
    /// every size (sub-cell to screen-wide), thin slivers, shared edges, off-screen and partly off-screen ones.
    /// `fill_range` without the whole-face reject (#160), triangle for triangle as before.
    fn fill_range_reference(buf: &mut DepthBuffer, sv: &[[f32; 3]], faces: &[Vec<usize>]) {
        for f in faces {
            if f.len() < 3 || f.iter().any(|k| *k >= sv.len() || sv[*k][0].is_nan()) {
                continue;
            }
            let pts: Vec<[f32; 2]> = f.iter().map(|k| [sv[*k][0], sv[*k][1]]).collect();
            if f.len() == 3 || crate::polygon2d::is_convex(&pts) {
                for i in 1..f.len() - 1 {
                    buf.triangle(sv[f[0]], sv[f[i]], sv[f[i + 1]]);
                }
            } else {
                for t in crate::polygon2d::triangulate(&pts) {
                    buf.triangle(sv[f[t[0]]], sv[f[t[1]]], sv[f[t[2]]]);
                }
            }
        }
    }

    #[test]
    fn face_reject_matches_the_per_triangle_fill() {
        // Faces from far below a cell to several cells wide, triangles, quads (convex and not), pentagons, faces
        // sitting on cell centres, off-screen faces, at several cell sizes and offsets.
        let mut s = 7u32;
        let mut rnd = || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        for (cell, x0) in [(1.0_f32, 0.0_f32), (1.777, 3.25), (2.5, -7.0), (0.5, 0.5)] {
            let mut sv: Vec<[f32; 3]> = vec![];
            let mut faces: Vec<Vec<usize>> = vec![];
            for i in 0..60_000 {
                let size = [0.05, 0.3, 1.0, 2.0, 6.0, 40.0][i % 6] * cell;
                let (cx, cy) = (rnd() * 140.0 - 10.0, rnd() * 90.0 - 10.0);
                let (cx, cy) = if i % 11 == 0 { ((cx * 0.5).floor() * 2.0 + x0 + 0.5 * cell, cy.floor() + 0.5 * cell) } else { (cx, cy) };
                let n = 3 + i % 3;
                let base = sv.len();
                for k in 0..n {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU + rnd() * 0.8;
                    let r = size * (0.3 + rnd()) * if i % 7 == 0 && k == 1 { 0.1 } else { 1.0 };
                    sv.push([cx + a.cos() * r, cy + a.sin() * r, 0.05 + rnd()]);
                }
                faces.push((base..base + n).collect());
            }
            let (mut a, mut b) = (DepthBuffer::new(x0, 0.0, 120.0, 70.0, cell), DepthBuffer::new(x0, 0.0, 120.0, 70.0, cell));
            fill_range(&mut a, &sv, &faces, 0);
            fill_range_reference(&mut b, &sv, &faces);
            assert!(a.d.iter().zip(&b.d).all(|(p, q)| p.to_bits() == q.to_bits()), "depth differs at cell {cell}");
            assert!(a.slope.iter().zip(&b.slope).all(|(p, q)| p.to_bits() == q.to_bits()), "slope differs at cell {cell}");
            assert!(a.d.iter().any(|v| v.is_finite()));
        }
    }

    #[test]
    fn triangle_matches_reference() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        for cell in [1.0f32, 1.78, 0.5, 3.0] {
            let mut fast = DepthBuffer::new(10.0, 20.0, 160.0, 90.0, cell);
            let mut slow = fast.like();
            for i in 0..60_000 {
                let scale = [0.05f32, 0.3, 1.0, 3.0, 12.0, 80.0, 400.0][i % 7];
                let (cx, cy) = (rnd() * 220.0 - 30.0, rnd() * 160.0 - 30.0);
                let mut p = || [cx + (rnd() - 0.5) * scale, cy + (rnd() - 0.5) * scale, rnd() * 2.0 - 0.5];
                let (a, b, c) = (p(), p(), p());
                // Every 11th triangle is a sliver, every 13th sits on the cell grid's centres exactly.
                let (b, c) = if i % 11 == 0 { ([a[0] + (b[0] - a[0]) * 20.0, a[1] + 0.01, b[2]], [a[0], a[1] + 0.02, c[2]]) } else { (b, c) };
                let (a, b, c) = if i % 13 == 0 {
                    let g = |v: f32| (v / cell).round() * cell + 0.5 * cell;
                    ([g(a[0]) + 10.0, g(a[1]) + 20.0, a[2]], [g(b[0]) + 10.0, g(b[1]) + 20.0, b[2]], [g(c[0]) + 10.0, g(c[1]) + 20.0, c[2]])
                } else {
                    (a, b, c)
                };
                fast.triangle(a, b, c);
                triangle_reference(&mut slow, a, b, c);
            }
            assert!(fast.d.iter().zip(&slow.d).all(|(x, y)| x.to_bits() == y.to_bits()), "depth differs at cell {cell}");
            assert!(fast.slope.iter().zip(&slow.slope).all(|(x, y)| x.to_bits() == y.to_bits()), "slope differs at cell {cell}");
            assert!(fast.d.iter().any(|v| v.is_finite()), "test drew nothing");
        }
    }

    /// The one-pass probe must decide exactly like the three separate checks it replaced (#168b): too few corners /
    /// bad index -> skip, a NaN-x corner -> clip, no cell centre in the box -> skip, else draw.
    #[test]
    fn probe_face_matches_the_three_old_checks() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f32 / (1u64 << 53) as f32
        };
        for cell in [0.7f32, 1.0, 1.8, 4.0] {
            let buf = DepthBuffer::new(0.0, 0.0, 200.0, 120.0, cell);
            let mut sv: Vec<[f32; 3]> = (0..400)
                .map(|_| {
                    let s = if rnd() < 0.5 { 0.3 } else { 30.0 };
                    [rnd() * 220.0 - 10.0, rnd() * 140.0 - 10.0 + s * 0.0, rnd()]
                })
                .collect();
            for p in sv.iter_mut().step_by(37) {
                p[0] = f32::NAN;
            }
            for _ in 0..60_000 {
                let n = (rnd() * 7.0) as usize; // 0..=6 corners
                let base = (rnd() * 395.0) as usize;
                let spread = if rnd() < 0.8 { 3 } else { 400 };
                let f: Vec<usize> = (0..n).map(|_| ((base + (rnd() * spread as f32) as usize) % 400) + if rnd() < 0.01 { 400 } else { 0 }).collect();
                let old = if f.len() < 3 || f.iter().any(|k| *k >= sv.len()) {
                    FaceProbe::Skip
                } else if f.iter().any(|k| sv[*k][0].is_nan()) {
                    FaceProbe::Behind
                } else if buf.misses_every_centre(f.iter().map(|k| sv[*k])) {
                    FaceProbe::Skip
                } else {
                    FaceProbe::Draw
                };
                assert_eq!(buf.probe_face(&sv, &f), old, "face {f:?} cell {cell}");
            }
        }
    }

    #[test]
    fn nearness_from_outside_matches_the_cpu_fill_and_takes_tilt_from_neighbours() {
        // The same tilted triangle, filled by `triangle` and given as a plain nearness image.
        let mut cpu = DepthBuffer::new(0.0, 0.0, 16.0, 16.0, 1.0);
        cpu.triangle([0.0, 0.0, 1.0], [16.0, 0.0, 1.0], [0.0, 16.0, 3.0]);
        let near: Vec<f32> = (0..16 * 16).map(|k| cpu.d[k]).collect();
        let img = DepthBuffer::from_nearness(0.0, 0.0, 1.0, 16, 16, near).unwrap();
        assert_eq!(img.cells(), (16, 16));
        // A point on the plane is visible, one clearly behind it is not, on both buffers.
        for b in [&cpu, &img] {
            assert!(b.visible(4.5, 4.5, 1.0 + 4.5 / 16.0 * 2.0, 1e-4));
            assert!(!b.visible(4.5, 4.5, 0.5, 1e-4));
        }
        // The tilt is about the same as the plane's (dn/dy = 2/16 per cell), not a silhouette's.
        let k = 8 * 16 + 8;
        assert!((img.slope[k] - cpu.slope[k]).abs() < 0.05, "{} vs {}", img.slope[k], cpu.slope[k]);
        // A step down to a far face does not count as tilt (the smaller side wins).
        let mut near = vec![5.0_f32; 8 * 8];
        for y in 0..8 {
            for x in 4..8 {
                near[y * 8 + x] = 1.0;
            }
        }
        let step = DepthBuffer::from_nearness(0.0, 0.0, 1.0, 8, 8, near).unwrap();
        assert_eq!(step.slope[3 * 8 + 3], 0.0);
        // Empty cells stay empty and a wrong size is refused.
        let hole = DepthBuffer::from_nearness(0.0, 0.0, 1.0, 2, 1, vec![f32::NEG_INFINITY, 2.0]).unwrap();
        assert!(hole.visible(0.5, 0.5, -100.0, 0.0));
        assert!(DepthBuffer::from_nearness(0.0, 0.0, 1.0, 2, 2, vec![0.0; 3]).is_none());
    }
}
