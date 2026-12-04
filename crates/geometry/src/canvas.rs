//! A tiny software canvas for the dense edit overlay: anti-aliased lines and discs into a premultiplied BGRA
//! buffer (the byte order gpui paints). A 100 000 face cage has far more edges and points than gpui can take as
//! vector paths every frame; drawing them here once per change and painting ONE image costs the same for any count.
//! Pure maths, no UI or GPU.

pub struct Canvas {
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA, row by row.
    pub px: Vec<u8>,
}

impl Canvas {
    /// A transparent canvas of `w` x `h` pixels (at least 1 x 1).
    pub fn new(w: u32, h: u32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        Self { w, h, px: vec![0; w as usize * h as usize * 4] }
    }

    /// Source-over blend of `rgb` with coverage `a` (0..1) onto pixel `(x, y)`; outside the canvas does nothing.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let a = a.min(1.0);
        let i = (y as usize * self.w as usize + x as usize) * 4;
        let keep = 1.0 - a;
        let d = &mut self.px[i..i + 4];
        d[0] = (rgb[2] as f32 * a + d[0] as f32 * keep + 0.5) as u8;
        d[1] = (rgb[1] as f32 * a + d[1] as f32 * keep + 0.5) as u8;
        d[2] = (rgb[0] as f32 * a + d[2] as f32 * keep + 0.5) as u8;
        d[3] = (255.0 * a + d[3] as f32 * keep + 0.5) as u8;
    }

    /// An anti-aliased line about one pixel wide (Xiaolin Wu), from `a` to `b` in pixels.
    pub fn line1(&mut self, a: [f32; 2], b: [f32; 2], rgb: [u8; 3]) {
        if ![a[0], a[1], b[0], b[1]].iter().all(|v| v.is_finite() && v.abs() < 1e6) {
            return;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (a[0], a[1], b[0], b[1]);
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            (x0, y0, x1, y1) = (y0, x0, y1, x1);
        }
        if x0 > x1 {
            (x0, x1, y0, y1) = (x1, x0, y1, y0);
        }
        let dx = x1 - x0;
        let grad = if dx.abs() < 1e-6 { 0.0 } else { (y1 - y0) / dx };
        let plot = |c: &mut Self, x: i32, y: i32, cov: f32| {
            if steep { c.blend(y, x, rgb, cov) } else { c.blend(x, y, rgb, cov) }
        };
        // One pixel column at a time: the line's height at the middle of the column, its one pixel of width split
        // between the two rows it straddles; the end columns count only as far as the line reaches into them.
        let (xa, xb) = (x0.floor() as i32, x1.floor() as i32);
        for x in xa..=xb {
            let cx = (x as f32 + 0.5).clamp(x0, x1);
            let yc = y0 + (cx - x0) * grad - 0.5;
            let cover = if xa == xb {
                (x1 - x0).clamp(0.0, 1.0)
            } else if x == xa {
                (xa as f32 + 1.0 - x0).clamp(0.0, 1.0)
            } else if x == xb {
                (x1 - xb as f32).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let yi = yc.floor();
            let f = yc - yi;
            plot(self, x, yi as i32, (1.0 - f) * cover);
            plot(self, x, yi as i32 + 1, f * cover);
        }
    }

    /// A line `width` pixels wide: parallel one-pixel lines side by side (width 1 is a single line).
    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, rgb: [u8; 3]) {
        let n = (width.round() as i32).max(1);
        if n == 1 {
            return self.line1(a, b, rgb);
        }
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy).max(1e-6);
        let (nx, ny) = (-dy / len, dx / len);
        for k in 0..n {
            let o = k as f32 - (n - 1) as f32 * 0.5;
            self.line1([a[0] + nx * o, a[1] + ny * o], [b[0] + nx * o, b[1] + ny * o], rgb);
        }
    }

    /// A filled disc of radius `r` pixels centred at `c`, soft one pixel at the rim.
    pub fn disc(&mut self, c: [f32; 2], r: f32, rgb: [u8; 3]) {
        if !(c[0].is_finite() && c[1].is_finite() && r.is_finite()) || r <= 0.0 {
            return;
        }
        let (x0, x1) = ((c[0] - r - 1.0).floor() as i32, (c[0] + r + 1.0).ceil() as i32);
        let (y0, y1) = ((c[1] - r - 1.0).floor() as i32, (c[1] + r + 1.0).ceil() as i32);
        // Squared distances decide the two easy cases (outside: nothing; well inside: full cover) so only the
        // one pixel wide rim pays for a square root.
        let (out2, in2) = ((r + 0.5) * (r + 0.5), if r > 0.5 { (r - 0.5) * (r - 0.5) } else { -1.0 });
        let w = self.w as usize;
        let (xs, xe) = (x0.max(0), x1.min(self.w as i32 - 1));
        if xs > xe {
            return;
        }
        let (c0, c1, c2) = (rgb[2] as f32, rgb[1] as f32, rgb[0] as f32); // B, G, R: the byte order of `px`
        let solid = [rgb[2], rgb[1], rgb[0], 255];
        for y in y0.max(0)..=y1.min(self.h as i32 - 1) {
            let dy = y as f32 + 0.5 - c[1];
            let dy2 = dy * dy;
            // dx * dx >= 0, so d2 >= dy2: a row whose dy2 is already out of range has no pixel to draw.
            if dy2 >= out2 {
                continue;
            }
            let base = y as usize * w;
            let row = &mut self.px[(base + xs as usize) * 4..(base + xe as usize + 1) * 4];
            for (k, d) in row.chunks_exact_mut(4).enumerate() {
                let dx = (xs + k as i32) as f32 + 0.5 - c[0];
                let d2 = dx * dx + dy2;
                if d2 >= out2 {
                    continue;
                }
                if d2 <= in2 {
                    d.copy_from_slice(&solid);
                } else {
                    // Same arithmetic, in the same order, as `blend`.
                    let a = (r + 0.5 - d2.sqrt()).clamp(0.0, 1.0);
                    if a <= 0.0 {
                        continue;
                    }
                    let keep = 1.0 - a;
                    d[0] = (c0 * a + d[0] as f32 * keep + 0.5) as u8;
                    d[1] = (c1 * a + d[1] as f32 * keep + 0.5) as u8;
                    d[2] = (c2 * a + d[2] as f32 * keep + 0.5) as u8;
                    d[3] = (255.0 * a + d[3] as f32 * keep + 0.5) as u8;
                }
            }
        }
    }

    /// The straightforward disc (every pixel of the bounding box through `blend`), kept as the reference the
    /// fast `disc` is tested and benchmarked against. Same pixels, slower.
    #[doc(hidden)]
    pub fn disc_plain(&mut self, c: [f32; 2], r: f32, rgb: [u8; 3]) {
        if !(c[0].is_finite() && c[1].is_finite() && r.is_finite()) || r <= 0.0 {
            return;
        }
        let (x0, x1) = ((c[0] - r - 1.0).floor() as i32, (c[0] + r + 1.0).ceil() as i32);
        let (y0, y1) = ((c[1] - r - 1.0).floor() as i32, (c[1] + r + 1.0).ceil() as i32);
        let (out2, in2) = ((r + 0.5) * (r + 0.5), if r > 0.5 { (r - 0.5) * (r - 0.5) } else { -1.0 });
        for y in y0.max(0)..=y1.min(self.h as i32 - 1) {
            let dy = y as f32 + 0.5 - c[1];
            for x in x0.max(0)..=x1.min(self.w as i32 - 1) {
                let dx = x as f32 + 0.5 - c[0];
                let d2 = dx * dx + dy * dy;
                if d2 >= out2 {
                    continue;
                }
                if d2 <= in2 {
                    let i = (y as usize * self.w as usize + x as usize) * 4;
                    self.px[i..i + 4].copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
                } else {
                    self.blend(x, y, rgb, (r + 0.5 - d2.sqrt()).clamp(0.0, 1.0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(c: &Canvas, x: u32, y: u32) -> u8 {
        c.px[(y as usize * c.w as usize + x as usize) * 4 + 3]
    }

    #[test]
    fn a_horizontal_line_fills_its_row_and_nothing_far_away() {
        let mut c = Canvas::new(20, 10);
        c.line1([2.0, 5.5], [17.0, 5.5], [255, 0, 0]);
        assert!(alpha(&c, 10, 5) > 200, "the row is covered");
        assert_eq!(alpha(&c, 10, 2), 0);
        assert_eq!(alpha(&c, 10, 8), 0);
        // premultiplied BGRA: red lands in byte 2
        let i = (5 * 20 + 10) * 4;
        assert!(c.px[i + 2] > 200 && c.px[i] < 30);
    }

    #[test]
    fn a_vertical_and_a_diagonal_line_leave_pixels() {
        let mut c = Canvas::new(20, 20);
        c.line1([5.5, 2.0], [5.5, 17.0], [0, 255, 0]);
        assert!(alpha(&c, 5, 10) > 200);
        let mut d = Canvas::new(20, 20);
        d.line1([1.0, 1.0], [18.0, 18.0], [0, 0, 255]);
        assert!((3..16).all(|k| (0..20).any(|x| alpha(&d, x, k) > 40)), "every row has some ink");
    }

    #[test]
    fn drawing_outside_or_with_bad_numbers_is_harmless() {
        let mut c = Canvas::new(8, 8);
        c.line1([-50.0, -50.0], [-10.0, -3.0], [1, 2, 3]);
        c.line1([f32::NAN, 0.0], [3.0, 3.0], [1, 2, 3]);
        c.disc([f32::INFINITY, 2.0], 3.0, [1, 2, 3]);
        c.line([0.0, 0.0], [100.0, 100.0], 3.0, [9, 9, 9]);
        assert_eq!(c.px.len(), 8 * 8 * 4);
    }

    #[test]
    fn a_disc_is_solid_inside_and_clear_outside() {
        let mut c = Canvas::new(20, 20);
        c.disc([10.0, 10.0], 4.0, [255, 255, 255]);
        assert_eq!(alpha(&c, 10, 10), 255);
        assert_eq!(alpha(&c, 10, 17), 0);
        assert_eq!(alpha(&c, 1, 1), 0);
    }

    #[test]
    fn disc_fast_paths_match_the_plain_formula() {
        for (cx, cy, r) in [(10.3, 9.7, 4.0), (5.0, 5.0, 0.4), (3.2, 12.9, 2.5), (-1.0, 4.0, 3.0), (18.5, 18.5, 7.2)] {
            let mut a = Canvas::new(20, 20);
            a.px.iter_mut().for_each(|b| *b = 77);
            let mut b = Canvas::new(20, 20);
            b.px.iter_mut().for_each(|b| *b = 77);
            a.disc([cx, cy], r, [200, 100, 50]);
            for y in 0..20i32 {
                for x in 0..20i32 {
                    let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                    b.blend(x, y, [200, 100, 50], (r + 0.5 - d).clamp(0.0, 1.0));
                }
            }
            assert_eq!(a.px, b.px, "disc {cx} {cy} {r}");
        }
    }

    #[test]
    fn a_wide_line_is_thicker_than_a_thin_one() {
        let ink = |w: f32| {
            let mut c = Canvas::new(30, 12);
            c.line([2.0, 6.0], [27.0, 6.0], w, [255, 255, 255]);
            c.px.chunks_exact(4).map(|p| p[3] as u32).sum::<u32>()
        };
        assert!(ink(3.0) > ink(1.0) * 2);
    }

    #[test]
    fn fast_disc_equals_plain_disc_on_random_discs() {
        let mut st = 0x9e37_79b9_u32;
        let mut rnd = || {
            st = st.wrapping_mul(1664525).wrapping_add(1013904223);
            (st >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut a = Canvas::new(64, 48);
        a.px.iter_mut().enumerate().for_each(|(i, b)| *b = (i * 7 % 251) as u8);
        let mut b = Canvas::new(64, 48);
        b.px.copy_from_slice(&a.px);
        for _ in 0..4000 {
            let (c, r) = ([rnd() * 90.0 - 13.0, rnd() * 70.0 - 11.0], rnd() * 6.0);
            let col = [(rnd() * 255.0) as u8, (rnd() * 255.0) as u8, (rnd() * 255.0) as u8];
            a.disc(c, r, col);
            b.disc_plain(c, r, col);
        }
        assert_eq!(a.px, b.px);
    }
}
