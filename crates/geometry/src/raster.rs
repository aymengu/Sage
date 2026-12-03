//! A tiny software depth buffer for the editor overlay: which parts of an edge or which points are hidden
//! behind solid faces. Pure maths, no UI or GPU.
//!
//! Values are **nearness** (bigger = closer to the eye) that is linear in screen space: `1 / z` for a
//! perspective view, `-z` for an orthographic one. Interpolating that linearly across a triangle is exact.

pub struct DepthBuffer {
    x0: f32,
    y0: f32,
    cell: f32,
    w: usize,
    h: usize,
    d: Vec<f32>,
}

impl DepthBuffer {
    /// A buffer for the screen rectangle `x0, y0, w, h` (in the caller's units), one cell per `cell` units.
    pub fn new(x0: f32, y0: f32, w: f32, h: f32, cell: f32) -> Self {
        let cell = if cell.is_finite() && cell > 0.0 { cell } else { 1.0 };
        let (cw, ch) = (((w / cell).ceil().max(1.0)) as usize, ((h / cell).ceil().max(1.0)) as usize);
        let (cw, ch) = (cw.min(4096), ch.min(4096));
        Self { x0, y0, cell, w: cw, h: ch, d: vec![f32::NEG_INFINITY; cw * ch] }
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
        let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let max_x = (a[0].max(b[0]).max(c[0]).ceil().min(self.w as f32 - 1.0)).max(-1.0);
        let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
        let max_y = (a[1].max(b[1]).max(c[1]).ceil().min(self.h as f32 - 1.0)).max(-1.0);
        if max_x < 0.0 || max_y < 0.0 {
            return;
        }
        let (max_x, max_y) = (max_x as usize, max_y as usize);
        let inv = 1.0 / area;
        let eps = -1e-4;
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv;
                let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 >= eps && w1 >= eps && w2 >= eps {
                    let n = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let cellv = &mut self.d[y * self.w + x];
                    if n > *cellv {
                        *cellv = n;
                    }
                }
            }
        }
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
    /// `n + bias` was drawn there. The bias keeps an edge from hiding behind the faces it belongs to.
    pub fn visible(&self, x: f32, y: f32, n: f32, bias: f32) -> bool {
        n + bias >= self.nearness_at(x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
