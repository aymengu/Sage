//! Screen-space helpers for a sculpt stroke, kept here (headless, tested) so the app's brush stays thin.
//!
//! * [`StrokeSpacer`]: dabs at an even distance along the mouse path, so a stroke's strength depends on how far the
//!   mouse travelled, not on how many mouse events (or frames) arrived, and a fast flick is not dotted.
//! * [`FrontDepth`] / [`FrontDepth::cutoff`]: which points under the brush circle are on the side facing the camera,
//!   so points on the far side of the mesh that project into the circle are left alone.

/// Dab spacing as a fraction of the brush radius (Blender's default is 10 % of the diameter; this is denser, close to
/// how often the old once-per-mouse-event brush dabbed at an ordinary stroke speed).
pub const SPACING: f32 = 0.1;
/// Most dabs one mouse event may place. A longer jump is still covered end to end, with the dabs spread wider.
pub const MAX_DABS_PER_MOVE: usize = 24;

/// Places dabs at a fixed distance along the path of the pointer. The first dab is where the stroke starts
/// ([`StrokeSpacer::new`] returns it); after that [`StrokeSpacer::advance`] walks from the last dab towards the pointer
/// and returns every dab position it passes, carrying the remainder to the next call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeSpacer {
    last: [f32; 2],
}

impl StrokeSpacer {
    pub fn new(start: [f32; 2]) -> Self {
        Self { last: start }
    }

    /// Where the last dab was placed.
    pub fn last(&self) -> [f32; 2] {
        self.last
    }

    /// Dabs from the last one towards `to`, `spacing` apart (at least 1 unit), at most `max` of them: when the pointer
    /// jumped further than `max * spacing`, the spacing grows for this call so the dabs still reach it. The pointer's
    /// own position gets a dab only when the distance lands on it; what is left over waits for the next move.
    pub fn advance(&mut self, to: [f32; 2], spacing: f32, max: usize) -> Vec<[f32; 2]> {
        let (dx, dy) = (to[0] - self.last[0], to[1] - self.last[1]);
        let dist = dx.hypot(dy);
        let mut step = if spacing.is_finite() { spacing.max(1.0) } else { 1.0 };
        if !dist.is_finite() || dist < step || max == 0 {
            return vec![];
        }
        if dist / step > max as f32 {
            step = dist / max as f32;
        }
        let n = ((dist / step).floor() as usize).min(max);
        let (ux, uy) = (dx / dist * step, dy / dist * step);
        let start = self.last;
        let out: Vec<[f32; 2]> = (1..=n).map(|i| [start[0] + ux * i as f32, start[1] + uy * i as f32]).collect();
        if let Some(l) = out.last() {
            self.last = *l;
        }
        out
    }
}

/// The view depth of the surface under the brush, gathered while the points are projected: the nearest depth among
/// points close to the brush centre (`inner`), and among every point inside the circle (`any`) as a fallback when no
/// point is that close. Two partial results from different threads combine with [`FrontDepth::merge`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrontDepth {
    pub inner: f32,
    pub any: f32,
}

impl Default for FrontDepth {
    fn default() -> Self {
        Self { inner: f32::INFINITY, any: f32::INFINITY }
    }
}

/// Points within this fraction of the brush radius (on screen) of its centre decide the surface depth.
pub const INNER: f32 = 0.25;
/// A point counts as on the near side while it is at most this many brush radii (in the world, at the surface)
/// deeper than the surface under the centre. 1.5 keeps a surface slanted up to about 56 degrees whole; the far side of
/// a shape at least as thick as the brush is wide is always deeper than that.
pub const DEPTH_SLACK: f32 = 1.5;

impl FrontDepth {
    /// Adds one projected point: `dd` its screen distance from the brush centre, `depth` its view depth.
    #[inline]
    pub fn add(&mut self, dd: f32, rad: f32, depth: f32) {
        if dd <= rad {
            self.any = self.any.min(depth);
            if dd <= rad * INNER {
                self.inner = self.inner.min(depth);
            }
        }
    }

    pub fn merge(self, o: Self) -> Self {
        Self { inner: self.inner.min(o.inner), any: self.any.min(o.any) }
    }

    /// The depth of the surface under the brush centre, if any point fell inside the circle.
    pub fn surface(&self) -> Option<f32> {
        let d = if self.inner.is_finite() { self.inner } else { self.any };
        d.is_finite().then_some(d)
    }

    /// The deepest view depth a point may have and still be brushed: the surface depth plus `DEPTH_SLACK` brush radii,
    /// with `world_radius(depth)` the brush radius in world units at a depth. Infinite when nothing is under the brush.
    pub fn cutoff(&self, world_radius: impl Fn(f32) -> f32) -> f32 {
        match self.surface() {
            Some(d) => d + DEPTH_SLACK * world_radius(d).max(0.0),
            None => f32::INFINITY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(s: &mut StrokeSpacer, path: &[[f32; 2]], spacing: f32) -> usize {
        path.iter().map(|p| s.advance(*p, spacing, MAX_DABS_PER_MOVE).len()).sum()
    }

    #[test]
    fn the_dab_count_follows_the_distance_not_the_number_of_events() {
        // The same 200-unit straight stroke sent as 4 big events or 200 small ones gives the same dabs.
        let mut coarse = StrokeSpacer::new([0.0, 0.0]);
        let mut fine = StrokeSpacer::new([0.0, 0.0]);
        let few: Vec<[f32; 2]> = (1..=4).map(|i| [i as f32 * 50.0, 0.0]).collect();
        let many: Vec<[f32; 2]> = (1..=200).map(|i| [i as f32, 0.0]).collect();
        assert_eq!(total(&mut coarse, &few, 10.0), 20);
        assert_eq!(total(&mut fine, &many, 10.0), 20);
        assert_eq!(coarse.last(), fine.last());
    }

    #[test]
    fn dabs_are_evenly_spaced_and_the_remainder_carries_over() {
        let mut s = StrokeSpacer::new([0.0, 0.0]);
        assert!(s.advance([6.0, 0.0], 10.0, 24).is_empty(), "less than one step: no dab yet");
        let d = s.advance([25.0, 0.0], 10.0, 24);
        assert_eq!(d, vec![[10.0, 0.0], [20.0, 0.0]]);
        assert_eq!(s.advance([30.0, 0.0], 10.0, 24), vec![[30.0, 0.0]]);
    }

    #[test]
    fn a_long_jump_is_capped_but_still_reaches_the_pointer() {
        let mut s = StrokeSpacer::new([0.0, 0.0]);
        let d = s.advance([0.0, 1000.0], 5.0, 24);
        assert_eq!(d.len(), 24);
        let end = d.last().unwrap();
        assert!((end[1] - 1000.0).abs() < 1e-3, "{end:?}");
        // Still evenly spaced.
        for w in d.windows(2) {
            assert!(((w[1][1] - w[0][1]) - 1000.0 / 24.0).abs() < 1e-3);
        }
    }

    #[test]
    fn bad_input_places_nothing() {
        let mut s = StrokeSpacer::new([0.0, 0.0]);
        assert!(s.advance([f32::NAN, 0.0], 10.0, 24).is_empty());
        assert!(s.advance([100.0, 0.0], 10.0, 0).is_empty());
        assert_eq!(s.last(), [0.0, 0.0]);
        // A zero / NaN spacing falls back to one unit.
        assert_eq!(s.advance([3.0, 0.0], 0.0, 24).len(), 3);
        assert_eq!(s.advance([5.0, 0.0], f32::NAN, 24).len(), 2);
    }

    /// A sphere of radius 1 seen from z = -10 (depth = z + 10), the brush centred on its middle: the near cap moves,
    /// the far cap (which projects into the same circle) does not.
    #[test]
    fn the_far_side_of_a_sphere_is_cut_off() {
        let rad_world = 0.5_f32;
        let pts: Vec<[f32; 3]> = (0..2000)
            .map(|i| {
                let t = i as f32 * 2.399963;
                let z = 1.0 - 2.0 * (i as f32 + 0.5) / 2000.0;
                let r = (1.0 - z * z).sqrt();
                [r * t.cos(), r * t.sin(), z]
            })
            .collect();
        // Orthographic for the test: screen distance = distance in x / y, radius in "screen" = world radius.
        let mut fd = FrontDepth::default();
        for p in &pts {
            fd.add(p[0].hypot(p[1]), rad_world, p[2] + 10.0);
        }
        let cut = fd.cutoff(|_| rad_world);
        let surf = fd.surface().unwrap();
        assert!((surf - 9.0).abs() < 0.05, "near pole at depth 9, got {surf}");
        let (mut near, mut far) = (0, 0);
        for p in pts.iter().filter(|p| p[0].hypot(p[1]) <= rad_world) {
            let ok = p[2] + 10.0 <= cut;
            if p[2] < 0.0 {
                assert!(ok, "a near-side point was cut: {p:?}");
                near += 1;
            } else {
                assert!(!ok, "a far-side point would move: {p:?}");
                far += 1;
            }
        }
        assert!(near > 50 && far > 50);
    }

    #[test]
    fn merge_and_fallback() {
        let mut a = FrontDepth::default();
        let mut b = FrontDepth::default();
        a.add(90.0, 100.0, 5.0); // inside the circle, not near the centre
        b.add(10.0, 100.0, 7.0); // near the centre
        b.add(200.0, 100.0, 1.0); // outside the circle: ignored
        let m = a.merge(b);
        assert_eq!(m.surface(), Some(7.0), "the centre decides when a point is there");
        assert_eq!(a.surface(), Some(5.0), "otherwise the nearest in the circle");
        assert_eq!(FrontDepth::default().cutoff(|_| 1.0), f32::INFINITY);
        assert_eq!(m.cutoff(|d| d * 0.1), 7.0 + DEPTH_SLACK * 0.7);
    }
}
