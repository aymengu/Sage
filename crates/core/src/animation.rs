//! Animation data: keyframes stored in the [`crate::Document`], changed only through ops
//! ([`crate::ops::SetKey`], [`crate::ops::SetAnimation`]), so keys undo, redo and save like everything else.
//!
//! The document keeps the *base* transform of an object; the animated **pose** at a frame is an
//! evaluated value (`Document::pose_at`, [`crate::eval`]). Playing or scrubbing the timeline only
//! changes which frame is evaluated, it never writes the document or its undo history.
//!
//! Today only position keys exist (what the prototype app has); rotation, scale and other tracks
//! are added here later without changing callers.

use forge_geometry::glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The keyframes of one object.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Animation {
    position: BTreeMap<i32, Vec3>,
}

impl Animation {
    pub fn is_empty(&self) -> bool {
        self.position.is_empty()
    }

    /// Position keys, earliest frame first.
    pub fn position_keys(&self) -> impl Iterator<Item = (i32, Vec3)> + '_ {
        self.position.iter().map(|(f, v)| (*f, *v))
    }

    pub fn has_position_key(&self, frame: i32) -> bool {
        self.position.contains_key(&frame)
    }

    /// The position at `frame`: linear between the two keys around it, the first / last key outside
    /// them, `None` when there are no keys (the object then keeps its base position).
    pub fn sample_position(&self, frame: i32) -> Option<Vec3> {
        let first = self.position.iter().next()?;
        let last = self.position.iter().next_back()?;
        if frame <= *first.0 {
            return Some(*first.1);
        }
        if frame >= *last.0 {
            return Some(*last.1);
        }
        let a = self.position.range(..=frame).next_back()?;
        let b = self.position.range(frame..).next()?;
        if a.0 == b.0 {
            return Some(*a.1);
        }
        let t = (frame - *a.0) as f32 / (*b.0 - *a.0) as f32;
        Some(*a.1 + (*b.1 - *a.1) * t)
    }

    /// A copy with every position key passed through `f` (used to move keys between coordinate spaces).
    pub fn map_positions(&self, f: impl Fn(Vec3) -> Vec3) -> Animation {
        Animation { position: self.position.iter().map(|(fr, v)| (*fr, f(*v))).collect() }
    }

    /// Set (`Some`) or remove (`None`) the key at `frame`; returns what was there.
    pub(crate) fn set_position_key(&mut self, frame: i32, value: Option<Vec3>) -> Option<Vec3> {
        match value {
            Some(v) => self.position.insert(frame, v),
            None => self.position.remove(&frame),
        }
    }
}
