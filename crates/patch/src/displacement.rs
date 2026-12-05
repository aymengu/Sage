//! The CPU side of sparse displacement (multires sculpting): one height tile per touched cage patch.
//!
//! A tile is `TILE_EDGE x TILE_EDGE` samples (row-major, x fastest) over the patch's uv square, heights as a
//! fraction of the patch's size (`patch_s` in the shaders), moved along the surface normal. Only patches that were
//! sculpted have a tile, so an untouched cage costs nothing. `uploads` hands the tiles to
//! `PatchRenderer::set_displacement`.
//!
//! `stamp` works in a patch's own uv, one patch at a time: near a patch edge it does not continue into the
//! neighbouring patch. [`crate::brush::stamp_across`] does that, through the cage's adjacency and the uv map
//! across each shared edge, so tiles agree along seams.

use crate::renderer::DISP_TILE_SAMPLES;
use std::collections::{BTreeMap, BTreeSet};

/// Samples along one side of a tile (`DISP_RES + 1`).
pub const TILE_EDGE: usize = 257;
const _: () = assert!(TILE_EDGE * TILE_EDGE == DISP_TILE_SAMPLES);

/// What `DispStore::set_tile` refuses.
#[derive(Debug, PartialEq, Eq)]
pub enum TileError {
    /// The tile does not hold `TILE_EDGE * TILE_EDGE` samples.
    WrongLength(usize),
    /// A sample is NaN or infinite.
    NotFinite,
}

/// What one stroke changed: each touched patch's tile as it was before (`None` = it had no tile). Made by
/// [`DispStore::begin_stroke`] / [`DispStore::end_stroke`], applied (undo AND redo) by [`DispStore::swap`].
/// It costs one tile per touched patch however many dabs the stroke had.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileDelta {
    old: BTreeMap<u32, Option<Box<[f32]>>>,
}

impl TileDelta {
    /// How many patches the stroke touched.
    pub fn len(&self) -> usize {
        self.old.len()
    }

    pub fn is_empty(&self) -> bool {
        self.old.is_empty()
    }
}

/// Height tiles by patch id; patches without an entry are flat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DispStore {
    tiles: BTreeMap<u32, Box<[f32]>>,
    /// The stroke being recorded (`begin_stroke`), if any.
    rec: Option<TileDelta>,
    /// Patches whose tile changed (made, changed or removed) since the last `take_dirty`, so the GPU copy can be
    /// brought up to date by rewriting only those (`PatchRenderer::update_displacement`).
    dirty: BTreeSet<u32>,
}

impl DispStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// How many patches have a tile.
    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    /// Memory the tiles take on the CPU (and, as f16, half of it on the GPU).
    pub fn bytes(&self) -> usize {
        self.tiles.len() * DISP_TILE_SAMPLES * 4
    }

    /// Starts recording: from now every change keeps the touched patch's old tile (once) until `end_stroke`.
    pub fn begin_stroke(&mut self) {
        self.rec = Some(TileDelta::default());
    }

    /// Stops recording and hands over what the stroke changed (`None`: nothing was touched, or no stroke was open).
    pub fn end_stroke(&mut self) -> Option<TileDelta> {
        self.rec.take().filter(|d| !d.is_empty())
    }

    /// Puts the tiles in `delta` back as they were and returns the delta that undoes that, so the same call
    /// serves undo and redo. Not recorded by an open stroke.
    pub fn swap(&mut self, delta: TileDelta) -> TileDelta {
        let mut back = TileDelta::default();
        for (patch, old) in delta.old {
            self.dirty.insert(patch);
            let now = self.tiles.remove(&patch);
            if let Some(t) = old {
                self.tiles.insert(patch, t);
            }
            back.old.insert(patch, now);
        }
        back
    }

    /// Keeps `patch`'s tile as it is now, the first time a recording stroke changes it.
    fn note(&mut self, patch: u32) {
        self.dirty.insert(patch);
        if let Some(r) = self.rec.as_mut() {
            r.old.entry(patch).or_insert_with(|| self.tiles.get(&patch).cloned());
        }
    }

    pub fn clear(&mut self) {
        let all: Vec<u32> = self.tiles.keys().copied().collect();
        all.into_iter().for_each(|p| self.note(p));
        self.tiles.clear();
    }

    pub fn remove(&mut self, patch: u32) -> bool {
        self.note(patch);
        self.tiles.remove(&patch).is_some()
    }

    pub fn tile(&self, patch: u32) -> Option<&[f32]> {
        self.tiles.get(&patch).map(|t| &t[..])
    }

    /// Replaces a patch's tile (for example a baked or loaded one).
    pub fn set_tile(&mut self, patch: u32, heights: Vec<f32>) -> Result<(), TileError> {
        if heights.len() != DISP_TILE_SAMPLES {
            return Err(TileError::WrongLength(heights.len()));
        }
        if heights.iter().any(|h| !h.is_finite()) {
            return Err(TileError::NotFinite);
        }
        self.note(patch);
        self.tiles.insert(patch, heights.into_boxed_slice());
        Ok(())
    }

    /// The height at `uv` (clamped to the patch), bilinear between samples; 0 for a patch without a tile.
    pub fn sample(&self, patch: u32, uv: [f32; 2]) -> f32 {
        let Some(t) = self.tiles.get(&patch) else { return 0.0 };
        let last = (TILE_EDGE - 1) as f32;
        let (fx, fy) = (uv[0].clamp(0.0, 1.0) * last, uv[1].clamp(0.0, 1.0) * last);
        let (x0, y0) = ((fx as usize).min(TILE_EDGE - 2), (fy as usize).min(TILE_EDGE - 2));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: usize, y: usize| t[y * TILE_EDGE + x];
        let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
        let bot = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
        top * (1.0 - ty) + bot * ty
    }

    /// Adds a round brush dab to a patch: `amount` at `centre` (patch uv) falling smoothly to 0 at `radius` (uv units;
    /// the patch is 1 wide). Returns how many samples changed. A tile is only made when a sample is touched, so a dab
    /// outside the patch, with no radius or no amount leaves the store as it was.
    pub fn stamp(&mut self, patch: u32, centre: [f32; 2], radius: f32, amount: f32) -> usize {
        if !(radius > 0.0) || !radius.is_finite() || amount == 0.0 || !amount.is_finite() || !centre[0].is_finite() || !centre[1].is_finite() {
            return 0;
        }
        let last = (TILE_EDGE - 1) as f32;
        let range = |c: f32| {
            let lo = ((c - radius) * last).ceil().max(0.0) as usize;
            let hi = (((c + radius) * last).floor().min(last)).max(-1.0);
            (lo, if hi < 0.0 { None } else { Some(hi as usize) })
        };
        let ((xl, xh), (yl, yh)) = (range(centre[0]), range(centre[1]));
        let (Some(xh), Some(yh)) = (xh, yh) else { return 0 };
        let weight = |x: usize, y: usize| {
            let d = ((x as f32 / last - centre[0]).powi(2) + (y as f32 / last - centre[1]).powi(2)).sqrt();
            let t = 1.0 - d / radius;
            if t > 0.0 { t * t * (3.0 - 2.0 * t) } else { 0.0 }
        };
        let touched = (yl..=yh).flat_map(|y| (xl..=xh).map(move |x| (x, y))).filter(|&(x, y)| weight(x, y) > 0.0).count();
        if touched == 0 {
            return 0;
        }
        self.note(patch);
        let tile = self.tiles.entry(patch).or_insert_with(|| vec![0.0; DISP_TILE_SAMPLES].into_boxed_slice());
        for y in yl..=yh {
            for x in xl..=xh {
                let w = weight(x, y);
                if w > 0.0 {
                    tile[y * TILE_EDGE + x] += amount * w;
                }
            }
        }
        touched
    }

    /// Drops tiles whose largest height is below `eps` (a sculpt that was undone by hand); returns how many.
    pub fn prune(&mut self, eps: f32) -> usize {
        let flat: Vec<u32> = self.tiles.iter().filter(|(_, t)| t.iter().fold(0.0_f32, |m, h| m.max(h.abs())) < eps).map(|(p, _)| *p).collect();
        flat.iter().for_each(|&p| self.note(p));
        flat.iter().for_each(|p| {
            self.tiles.remove(p);
        });
        flat.len()
    }

    /// The patches changed since the last call (made, changed or removed), in order, and forgets them. After a full
    /// `uploads` to the GPU call it to start from clean.
    pub fn take_dirty(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dirty).into_iter().collect()
    }

    /// The changed patches as `PatchRenderer::update_displacement` takes them: each with its tile now, `None` when
    /// it has none any more. Forgets them, as `take_dirty`.
    pub fn take_changes(&mut self) -> Vec<(u32, Option<&[f32]>)> {
        let dirty = std::mem::take(&mut self.dirty);
        dirty.into_iter().map(|p| (p, self.tiles.get(&p).map(|t| &t[..]))).collect()
    }

    /// The tiles in patch order, the shape `PatchRenderer::set_displacement` takes.
    pub fn uploads(&self) -> Vec<(u32, &[f32])> {
        self.tiles.iter().map(|(p, t)| (*p, &t[..])).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &DispStore, p: u32, x: usize, y: usize) -> f32 {
        s.tile(p).map_or(0.0, |t| t[y * TILE_EDGE + x])
    }

    #[test]
    fn changes_are_tracked_until_taken() {
        let mut s = DispStore::new();
        assert!(s.take_dirty().is_empty());
        s.stamp(3, [0.5, 0.5], 0.2, 1.0);
        s.stamp(1, [0.5, 0.5], 0.2, 1.0);
        s.stamp(3, [0.4, 0.5], 0.2, 1.0);
        assert_eq!(s.take_dirty(), vec![1, 3]);
        assert!(s.take_dirty().is_empty(), "taken");
        // A dab that touches nothing marks nothing; remove / set_tile / clear / swap do.
        s.stamp(7, [5.0, 5.0], 0.1, 1.0);
        assert!(s.take_dirty().is_empty());
        s.begin_stroke();
        s.remove(1);
        s.set_tile(9, vec![0.5; DISP_TILE_SAMPLES]).unwrap();
        let d = s.end_stroke().unwrap();
        let ch = s.take_changes();
        assert_eq!(ch.iter().map(|(p, t)| (*p, t.is_some())).collect::<Vec<_>>(), vec![(1, false), (9, true)]);
        s.swap(d);
        assert_eq!(s.take_dirty(), vec![1, 9]);
        s.clear();
        assert_eq!(s.take_dirty(), vec![1, 3]);
    }

    #[test]
    fn a_stroke_undoes_and_redoes_exactly() {
        let mut s = DispStore::new();
        s.stamp(1, [0.5, 0.5], 0.2, 0.3); // an earlier stroke, not recorded
        let before = s.clone();
        s.begin_stroke();
        s.stamp(1, [0.4, 0.5], 0.2, 0.1);
        s.stamp(1, [0.6, 0.5], 0.2, 0.1); // the same patch twice: one saved tile
        s.stamp(2, [0.5, 0.5], 0.2, 0.5); // a patch that had no tile
        let after = s.clone();
        let d = s.end_stroke().expect("the stroke changed tiles");
        assert_eq!(d.len(), 2);
        let redo = s.swap(d);
        assert_eq!(s.tile(1), before.tile(1));
        assert!(s.tile(2).is_none(), "a tile the stroke made is taken away again");
        let d2 = s.swap(redo);
        assert_eq!(s.tile(1), after.tile(1));
        assert_eq!(s.tile(2), after.tile(2));
        assert_eq!(d2.len(), 2, "and the inverse works again");
    }

    #[test]
    fn a_stroke_that_touches_nothing_has_no_delta_and_swaps_are_not_recorded() {
        let mut s = DispStore::new();
        s.begin_stroke();
        s.stamp(0, [3.0, 3.0], 0.1, 0.5);
        assert!(s.end_stroke().is_none());
        assert!(s.end_stroke().is_none(), "nothing open");
        s.begin_stroke();
        s.stamp(0, [0.5, 0.5], 0.1, 0.5);
        let d = s.end_stroke().unwrap();
        s.begin_stroke();
        let back = s.swap(d);
        assert!(s.end_stroke().is_none(), "undo itself is not a stroke");
        assert_eq!(back.len(), 1);
    }

    #[test]
    fn clear_remove_set_tile_and_prune_are_recorded() {
        let mut s = DispStore::new();
        s.stamp(0, [0.5, 0.5], 0.2, 0.3);
        s.stamp(1, [0.5, 0.5], 0.2, 0.3);
        s.stamp(2, [0.5, 0.5], 0.2, 0.0001);
        let before = s.clone();
        s.begin_stroke();
        s.remove(0);
        s.set_tile(1, vec![0.0; DISP_TILE_SAMPLES]).unwrap();
        s.prune(1.0);
        s.clear();
        let d = s.end_stroke().unwrap();
        assert!(s.is_empty());
        s.swap(d);
        assert_eq!(s, before);
    }

    #[test]
    fn a_stamp_peaks_at_the_centre_and_stops_at_the_radius() {
        let mut s = DispStore::new();
        let n = s.stamp(3, [0.5, 0.5], 0.25, 0.4);
        assert!(n > 0);
        assert_eq!(s.len(), 1);
        assert!((at(&s, 3, 128, 128) - 0.4).abs() < 1e-6, "full amount at the centre");
        // 0.25 of the patch = 64 samples: the rim and beyond are untouched.
        assert_eq!(at(&s, 3, 128 + 64, 128), 0.0);
        assert_eq!(at(&s, 3, 128, 128 - 70), 0.0);
        // Round and symmetric.
        assert_eq!(at(&s, 3, 128 + 30, 128), at(&s, 3, 128 - 30, 128));
        assert_eq!(at(&s, 3, 128, 128 + 30), at(&s, 3, 128 + 30, 128));
        // Falls off monotonically along a row.
        assert!(at(&s, 3, 128, 128) > at(&s, 3, 140, 128) && at(&s, 3, 140, 128) > at(&s, 3, 170, 128) && at(&s, 3, 170, 128) > 0.0);
    }

    #[test]
    fn stamps_add_and_a_negative_amount_digs() {
        let mut s = DispStore::new();
        s.stamp(0, [0.5, 0.5], 0.2, 0.3);
        s.stamp(0, [0.5, 0.5], 0.2, 0.3);
        assert!((at(&s, 0, 128, 128) - 0.6).abs() < 1e-6);
        s.stamp(0, [0.5, 0.5], 0.2, -0.6);
        assert!(at(&s, 0, 128, 128).abs() < 1e-6);
        assert_eq!(s.prune(1e-4), 1, "a dug-out tile is dropped");
        assert!(s.is_empty());
    }

    #[test]
    fn a_stamp_that_touches_nothing_makes_no_tile() {
        let mut s = DispStore::new();
        assert_eq!(s.stamp(1, [2.0, 0.5], 0.2, 0.3), 0, "wholly outside the patch");
        assert_eq!(s.stamp(1, [-0.5, 0.5], 0.2, 0.3), 0);
        assert_eq!(s.stamp(1, [0.5, 0.5], 0.0, 0.3), 0, "no radius");
        assert_eq!(s.stamp(1, [0.5, 0.5], 0.2, 0.0), 0, "no amount");
        assert_eq!(s.stamp(1, [0.5, 0.5], f32::NAN, 0.3), 0);
        assert_eq!(s.stamp(1, [f32::NAN, 0.5], 0.2, 0.3), 0);
        assert!(s.is_empty());
    }

    #[test]
    fn a_stamp_on_the_corner_is_clipped_to_the_patch() {
        let mut s = DispStore::new();
        let corner = s.stamp(0, [0.0, 0.0], 0.1, 0.5);
        let inside = DispStore::new().stamp(1, [0.5, 0.5], 0.1, 0.5);
        assert!(corner > 0 && corner < inside, "a quarter of the dab: {corner} vs {inside}");
        assert!((at(&s, 0, 0, 0) - 0.5).abs() < 1e-6);
        // A dab reaching over an edge still marks the samples on it.
        let mut e = DispStore::new();
        assert!(e.stamp(0, [1.0, 0.5], 0.05, 0.2) > 0);
        assert!((at(&e, 0, 256, 128) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn sample_is_bilinear_and_flat_without_a_tile() {
        let mut s = DispStore::new();
        assert_eq!(s.sample(9, [0.3, 0.3]), 0.0);
        let mut t = vec![0.0_f32; DISP_TILE_SAMPLES];
        t[10 * TILE_EDGE + 10] = 1.0;
        s.set_tile(9, t).unwrap();
        let px = 1.0 / 256.0;
        assert!((s.sample(9, [10.0 * px, 10.0 * px]) - 1.0).abs() < 1e-5);
        assert!((s.sample(9, [10.5 * px, 10.0 * px]) - 0.5).abs() < 1e-5, "halfway to the next sample");
        assert!((s.sample(9, [10.5 * px, 10.5 * px]) - 0.25).abs() < 1e-5);
        assert_eq!(s.sample(9, [5.0, -3.0]), 0.0, "clamped to the corner sample, which is 0 here");
    }

    #[test]
    fn set_tile_checks_length_and_values() {
        let mut s = DispStore::new();
        assert_eq!(s.set_tile(0, vec![0.0; 10]), Err(TileError::WrongLength(10)));
        let mut t = vec![0.0; DISP_TILE_SAMPLES];
        t[7] = f32::INFINITY;
        assert_eq!(s.set_tile(0, t), Err(TileError::NotFinite));
        assert!(s.is_empty());
    }

    #[test]
    fn uploads_come_in_patch_order_and_bytes_count_tiles() {
        let mut s = DispStore::new();
        for p in [7, 2, 5] {
            s.stamp(p, [0.5, 0.5], 0.1, 0.1);
        }
        let ids: Vec<u32> = s.uploads().iter().map(|u| u.0).collect();
        assert_eq!(ids, vec![2, 5, 7]);
        assert_eq!(s.bytes(), 3 * 257 * 257 * 4);
        assert!(s.remove(5) && !s.remove(5));
        s.clear();
        assert!(s.uploads().is_empty());
    }

    #[test]
    fn stamped_tiles_go_to_the_renderer_and_move_the_surface() {
        use crate::{Cage, PatchParams, PatchRenderer, PatchView};
        use glam::{vec3, Vec3};
        let Ok(mut r) = PatchRenderer::new() else {
            eprintln!("skipping GPU test: no adapter");
            return;
        };
        let pos = vec![
            vec3(-1.0, -1.0, -1.0),
            vec3(1.0, -1.0, -1.0),
            vec3(1.0, 1.0, -1.0),
            vec3(-1.0, 1.0, -1.0),
            vec3(-1.0, -1.0, 1.0),
            vec3(1.0, -1.0, 1.0),
            vec3(1.0, 1.0, 1.0),
            vec3(-1.0, 1.0, 1.0),
        ];
        let quads = vec![[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let cage = Cage::from_quads(pos, quads).unwrap().refine_to(24).unwrap();
        let mut gc = r.upload(&cage).unwrap();
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let params = PatchParams { occlusion: false, ..Default::default() };
        let covered = |f: &crate::renderer::Frame| {
            let bg = params.background;
            (0..(f.width * f.height) as usize)
                .filter(|&i| (0..3).any(|k| (f.rgba[i * 4 + k] as f32 - bg[k] * 255.0).abs() > 2.0))
                .count() as i64
        };
        let base = covered(&r.render(&gc, &view, &params, 128, 128));
        let mut store = DispStore::new();
        for p in 0..gc.patch_count() {
            store.stamp(p, [0.5, 0.5], 0.7, 0.5);
        }
        r.set_displacement(&mut gc, &store.uploads()).unwrap();
        let bumped = covered(&r.render(&gc, &view, &params, 128, 128));
        assert!(bumped > base + base / 50, "a bump on every patch must grow the silhouette: {bumped} vs {base}");
    }

    /// The per-dab path (`update_displacement` with only the changed patches) draws exactly what a full
    /// `set_displacement` of the same store draws: changed tiles, new patches, a removed tile; and it refuses (changing
    /// nothing) when the new patches do not fit the spare slots.
    #[test]
    fn changed_tiles_in_place_draw_the_same_as_a_full_upload() {
        use crate::{Cage, PatchParams, PatchRenderer, PatchView};
        use glam::{vec3, Vec3};
        let Ok(mut r) = PatchRenderer::new() else {
            eprintln!("skipping GPU test: no adapter");
            return;
        };
        let pos = vec![
            vec3(-1.0, -1.0, -1.0),
            vec3(1.0, -1.0, -1.0),
            vec3(1.0, 1.0, -1.0),
            vec3(-1.0, 1.0, -1.0),
            vec3(-1.0, -1.0, 1.0),
            vec3(1.0, -1.0, 1.0),
            vec3(1.0, 1.0, 1.0),
            vec3(-1.0, 1.0, 1.0),
        ];
        let quads = vec![[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let cage = Cage::from_quads(pos, quads).unwrap().refine_to(24).unwrap();
        let mut inc = r.upload(&cage).unwrap();
        let n = inc.patch_count();
        assert!(n >= 24);
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let params = PatchParams { occlusion: false, ..Default::default() };
        let mut store = DispStore::new();
        // No full upload yet: nothing to update in place.
        store.stamp(0, [0.5, 0.5], 0.5, 0.3);
        assert!(!r.update_displacement(&mut inc, &store.take_changes()).unwrap());
        for p in (0..n).step_by(2) {
            store.stamp(p, [0.5, 0.5], 0.6, 0.4);
        }
        r.set_displacement(&mut inc, &store.uploads()).unwrap();
        store.take_dirty();
        // Change existing tiles, reach a few new patches, remove one.
        store.stamp(2, [0.3, 0.6], 0.4, -0.3);
        store.stamp(1, [0.5, 0.5], 0.6, 0.5);
        store.stamp(3, [0.5, 0.5], 0.6, 0.2);
        store.remove(4);
        assert!(r.update_displacement(&mut inc, &store.take_changes()).unwrap());
        let a = r.render(&inc, &view, &params, 128, 128).rgba;
        let mut full = r.upload(&cage).unwrap();
        r.set_displacement(&mut full, &store.uploads()).unwrap();
        let b = r.render(&full, &view, &params, 128, 128).rgba;
        assert_eq!(a, b, "in-place update must match a full upload");
        // More new patches than spare slots: refused, nothing changed, the full upload then works.
        let mut small = r.upload(&cage).unwrap();
        let mut s2 = DispStore::new();
        s2.stamp(0, [0.5, 0.5], 0.6, 0.4);
        r.set_displacement(&mut small, &s2.uploads()).unwrap();
        s2.take_dirty();
        let before = r.render(&small, &view, &params, 128, 128).rgba;
        for p in 1..n {
            s2.stamp(p, [0.5, 0.5], 0.6, 0.4);
        }
        let ch: Vec<(u32, Option<Vec<f32>>)> = s2.take_changes().into_iter().map(|(p, t)| (p, t.map(|t| t.to_vec()))).collect();
        let ch_ref: Vec<(u32, Option<&[f32]>)> = ch.iter().map(|(p, t)| (*p, t.as_deref())).collect();
        if ch_ref.len() as u64 > crate::renderer::DISP_SPARE_SLOTS_PUB {
            assert!(!r.update_displacement(&mut small, &ch_ref).unwrap());
            assert_eq!(r.render(&small, &view, &params, 128, 128).rgba, before);
        }
        // Bad input is refused the same way as by set_displacement.
        assert!(r.update_displacement(&mut inc, &[(n, None)]).is_err());
        let nan = vec![f32::NAN; DISP_TILE_SAMPLES];
        assert!(r.update_displacement(&mut inc, &[(2, Some(&nan[..]))]).is_err());
        assert_eq!(r.render(&inc, &view, &params, 128, 128).rgba, a, "a refused update changes nothing");
    }

    /// Not a speed test (nothing asserted): one dab's GPU tile cost with 50 tiles made, full repack vs in place.
    /// `cargo test --release -p sage-patch dab_tile_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dab_tile_cost_full_vs_in_place() {
        use crate::{Cage, PatchRenderer};
        use glam::vec3;
        let Ok(r) = PatchRenderer::new() else { return };
        let pos = vec![vec3(-1.0, -1.0, -1.0), vec3(1.0, -1.0, -1.0), vec3(1.0, 1.0, -1.0), vec3(-1.0, 1.0, -1.0), vec3(-1.0, -1.0, 1.0), vec3(1.0, -1.0, 1.0), vec3(1.0, 1.0, 1.0), vec3(-1.0, 1.0, 1.0)];
        let quads = vec![[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let cage = Cage::from_quads(pos, quads).unwrap().refine_to(100).unwrap();
        let mut gc = r.upload(&cage).unwrap();
        let mut store = DispStore::new();
        for p in 0..50.min(gc.patch_count()) {
            store.stamp(p, [0.5, 0.5], 0.6, 0.4);
        }
        r.set_displacement(&mut gc, &store.uploads()).unwrap();
        store.take_dirty();
        let reps = 10;
        let t = std::time::Instant::now();
        for i in 0..reps {
            store.stamp(i % 3, [0.5, 0.5], 0.3, 0.01);
            r.set_displacement(&mut gc, &store.uploads()).unwrap();
            store.take_dirty();
        }
        let full = t.elapsed().as_secs_f64() * 1e3 / reps as f64;
        let t = std::time::Instant::now();
        for i in 0..reps {
            store.stamp(i % 3, [0.5, 0.5], 0.3, 0.01);
            assert!(r.update_displacement(&mut gc, &store.take_changes()).unwrap());
        }
        let inc = t.elapsed().as_secs_f64() * 1e3 / reps as f64;
        println!("50 tiles, one dab touching 1 tile: full repack {full:.1} ms, in place {inc:.2} ms");
    }
}
