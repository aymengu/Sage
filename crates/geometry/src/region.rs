//! A screen-space region for the selection tools (Select Box / Circle / Lasso): what a point, a
//! segment or a polygon on screen has to do to count as "inside". Pure 2D, no UI.

use crate::polygon2d;

/// The shape a selection tool sweeps over the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    /// Select Box: two opposite corners, in any order.
    Rect { min: [f32; 2], max: [f32; 2] },
    /// Select Circle: centre and radius.
    Circle { c: [f32; 2], r: f32 },
    /// Select Lasso: the closed outline the mouse drew (the last point joins the first).
    Lasso(Vec<[f32; 2]>),
}

fn finite(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

/// Distance from `q` to the segment `a`-`b`.
fn dist_to_segment(a: [f32; 2], b: [f32; 2], q: [f32; 2]) -> f32 {
    let (d, e) = ([q[0] - a[0], q[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let t = ((d[0] * e[0] + d[1] * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-12)).clamp(0.0, 1.0);
    (d[0] - e[0] * t).hypot(d[1] - e[1] * t)
}

/// Do the segments `a`-`b` and `c`-`d` cross (touching ends count)?
fn segments_cross(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let cr = |o: [f32; 2], p: [f32; 2], q: [f32; 2]| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    let (d1, d2, d3, d4) = (cr(c, d, a), cr(c, d, b), cr(a, b, c), cr(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return true;
    }
    let on = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| cr(p, q, r) == 0.0 && r[0] >= p[0].min(q[0]) && r[0] <= p[0].max(q[0]) && r[1] >= p[1].min(q[1]) && r[1] <= p[1].max(q[1]);
    on(c, d, a) || on(c, d, b) || on(a, b, c) || on(a, b, d)
}

impl Region {
    /// A box from two corners given in any order.
    pub fn rect(a: [f32; 2], b: [f32; 2]) -> Self {
        // `f32::min` skips a NaN, which would turn a NaN corner into a real box: keep it NaN so the region is invalid.
        if a.iter().chain(b.iter()).any(|v| v.is_nan()) {
            return Region::Rect { min: [f32::NAN; 2], max: [f32::NAN; 2] };
        }
        Region::Rect { min: [a[0].min(b[0]), a[1].min(b[1])], max: [a[0].max(b[0]), a[1].max(b[1])] }
    }

    /// Can anything be inside? (NaN corners, a lasso with fewer than 3 points or a circle with no radius select nothing.)
    pub fn is_valid(&self) -> bool {
        match self {
            Region::Rect { min, max } => !min.iter().chain(max.iter()).any(|v| v.is_nan()),
            Region::Circle { c, r } => finite(*c) && r.is_finite() && *r > 0.0,
            Region::Lasso(p) => p.len() >= 3 && p.iter().all(|q| finite(*q)),
        }
    }

    /// Is the screen point inside?
    pub fn contains(&self, q: [f32; 2]) -> bool {
        if !self.is_valid() || !finite(q) {
            return false;
        }
        match self {
            Region::Rect { min, max } => q[0] >= min[0] && q[0] <= max[0] && q[1] >= min[1] && q[1] <= max[1],
            Region::Circle { c, r } => (q[0] - c[0]).hypot(q[1] - c[1]) <= *r,
            Region::Lasso(p) => polygon2d::contains(p, q),
        }
    }

    /// Does any part of the segment `a`-`b` lie inside?
    pub fn hits_segment(&self, a: [f32; 2], b: [f32; 2]) -> bool {
        if !self.is_valid() || !finite(a) || !finite(b) {
            return false;
        }
        match self {
            Region::Rect { min, max } => polygon2d::segment_hits_rect(a, b, *min, *max),
            Region::Circle { c, r } => dist_to_segment(a, b, *c) <= *r,
            Region::Lasso(p) => {
                self.contains(a) || self.contains(b) || (0..p.len()).any(|k| segments_cross(a, b, p[k], p[(k + 1) % p.len()]))
            }
        }
    }

    /// Does the polygon overlap the region at all (a corner inside, an edge crossing it, or the region wholly inside the polygon)?
    pub fn hits_polygon(&self, poly: &[[f32; 2]]) -> bool {
        if !self.is_valid() || poly.len() < 3 || poly.iter().any(|q| !finite(*q)) {
            return false;
        }
        match self {
            Region::Rect { min, max } => polygon2d::polygon_hits_rect(poly, *min, *max),
            Region::Circle { c, .. } => (0..poly.len()).any(|k| self.hits_segment(poly[k], poly[(k + 1) % poly.len()])) || polygon2d::contains(poly, *c),
            Region::Lasso(p) => {
                (0..poly.len()).any(|k| self.hits_segment(poly[k], poly[(k + 1) % poly.len()])) || p.iter().any(|q| polygon2d::contains(poly, *q))
            }
        }
    }

    /// Does the middle of a face count? Select Box counts a face when it overlaps the box at all
    /// (`hits_polygon`); Circle and Lasso judge it by the face's middle, like Blender's face dot.
    pub fn picks_face(&self, poly: &[[f32; 2]]) -> bool {
        if poly.len() < 3 || poly.iter().any(|q| !finite(*q)) {
            return false;
        }
        let k = poly.len() as f32;
        let mid = [poly.iter().map(|p| p[0]).sum::<f32>() / k, poly.iter().map(|p| p[1]).sum::<f32>() / k];
        match self {
            Region::Rect { .. } => self.contains(mid) || self.hits_polygon(poly),
            _ => self.contains(mid),
        }
    }

    /// The smallest rectangle round the region (for a cheap pre-test), as `(min, max)`.
    pub fn bounds(&self) -> Option<([f32; 2], [f32; 2])> {
        if !self.is_valid() {
            return None;
        }
        Some(match self {
            Region::Rect { min, max } => (*min, *max),
            Region::Circle { c, r } => ([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]),
            Region::Lasso(p) => (
                [p.iter().map(|q| q[0]).fold(f32::MAX, f32::min), p.iter().map(|q| q[1]).fold(f32::MAX, f32::min)],
                [p.iter().map(|q| q[0]).fold(f32::MIN, f32::max), p.iter().map(|q| q[1]).fold(f32::MIN, f32::max)],
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_takes_corners_in_any_order() {
        let r = Region::rect([10.0, 10.0], [0.0, 0.0]);
        assert!(r.contains([5.0, 5.0]) && !r.contains([11.0, 5.0]));
    }

    #[test]
    fn circle_contains_and_touches_segments() {
        let c = Region::Circle { c: [0.0, 0.0], r: 5.0 };
        assert!(c.contains([3.0, 4.0]) && !c.contains([4.0, 4.0]));
        // a segment passing 4 units from the middle touches, one passing 6 units away does not, even when both ends are outside
        assert!(c.hits_segment([-20.0, 4.0], [20.0, 4.0]));
        assert!(!c.hits_segment([-20.0, 6.0], [20.0, 6.0]));
        // ...and it must really reach the circle: a segment that stops short does not touch
        assert!(!c.hits_segment([10.0, 0.0], [20.0, 0.0]));
    }

    #[test]
    fn circle_without_radius_or_with_nan_selects_nothing() {
        assert!(!Region::Circle { c: [0.0, 0.0], r: 0.0 }.contains([0.0, 0.0]));
        assert!(!Region::Circle { c: [f32::NAN, 0.0], r: 5.0 }.contains([0.0, 0.0]));
        assert!(!Region::Circle { c: [0.0, 0.0], r: 5.0 }.contains([f32::NAN, 0.0]));
    }

    fn triangle() -> Region {
        Region::Lasso(vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]])
    }

    #[test]
    fn lasso_contains_by_even_odd() {
        let l = triangle();
        assert!(l.contains([2.0, 2.0]) && !l.contains([8.0, 8.0]));
    }

    #[test]
    fn lasso_touches_a_segment_that_crosses_it_with_both_ends_outside() {
        let l = triangle();
        assert!(l.hits_segment([-5.0, 2.0], [15.0, 2.0]));
        assert!(!l.hits_segment([-5.0, 12.0], [15.0, 12.0]));
    }

    #[test]
    fn lasso_with_fewer_than_three_points_selects_nothing() {
        let l = Region::Lasso(vec![[0.0, 0.0], [5.0, 5.0]]);
        assert!(!l.is_valid() && !l.contains([1.0, 1.0]) && !l.hits_segment([0.0, 0.0], [5.0, 5.0]));
    }

    #[test]
    fn polygons_overlap_when_a_corner_an_edge_or_the_whole_region_is_inside() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        // circle wholly inside the polygon
        assert!(Region::Circle { c: [5.0, 5.0], r: 1.0 }.hits_polygon(&square));
        // circle touching only the edge
        assert!(Region::Circle { c: [12.0, 5.0], r: 2.5 }.hits_polygon(&square));
        assert!(!Region::Circle { c: [14.0, 5.0], r: 2.5 }.hits_polygon(&square));
        // small lasso wholly inside the polygon
        assert!(Region::Lasso(vec![[4.0, 4.0], [6.0, 4.0], [5.0, 6.0]]).hits_polygon(&square));
        // lasso far away
        assert!(!Region::Lasso(vec![[20.0, 20.0], [30.0, 20.0], [25.0, 30.0]]).hits_polygon(&square));
    }

    #[test]
    fn circle_and_lasso_pick_a_face_by_its_middle_but_box_by_overlap() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        // overlaps the face's corner, middle (5, 5) is outside
        assert!(Region::rect([8.0, 8.0], [20.0, 20.0]).picks_face(&square));
        assert!(!Region::Circle { c: [12.0, 12.0], r: 4.0 }.picks_face(&square));
        assert!(Region::Circle { c: [6.0, 6.0], r: 2.0 }.picks_face(&square));
        assert!(Region::Lasso(vec![[3.0, 3.0], [8.0, 3.0], [8.0, 8.0], [3.0, 8.0]]).picks_face(&square));
    }

    #[test]
    fn bounds_cover_the_shape() {
        assert_eq!(Region::Circle { c: [10.0, 10.0], r: 2.0 }.bounds(), Some(([8.0, 8.0], [12.0, 12.0])));
        assert_eq!(triangle().bounds(), Some(([0.0, 0.0], [10.0, 10.0])));
        assert_eq!(Region::Lasso(vec![]).bounds(), None);
    }
}
