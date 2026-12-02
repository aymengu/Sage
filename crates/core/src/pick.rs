//! Picking against the evaluated scene, headless: which mesh object does a world-space ray hit.
//! The UI builds the ray from the mouse; nothing here knows about a window or a GPU.

use crate::eval::EvaluatedObject;
use crate::ids::ObjectId;
use forge_geometry::glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pick {
    pub object: ObjectId,
    /// Distance along the ray in units of the ray direction (world space).
    pub t: f32,
    pub face: usize,
}

/// The nearest mesh hit by the world-space ray `origin + t * dir`, among `scene` (hidden objects are
/// not in an evaluated scene, so they cannot be picked). Each mesh is tested in its own space with
/// the ray moved through the inverse of its world matrix, so scaled / rotated / parented objects work
/// and `t` stays comparable between objects. Cameras and lights (no mesh) are never hit; a object
/// scaled to nothing is skipped.
pub fn pick_object(scene: &[EvaluatedObject], origin: Vec3, dir: Vec3) -> Option<Pick> {
    let mut best: Option<Pick> = None;
    for e in scene {
        let Some(mesh) = e.geometry.mesh.as_ref() else { continue };
        if e.world.determinant().abs() < 1e-12 {
            continue;
        }
        let inv = e.world.inverse();
        let (o, d) = (inv.transform_point3(origin), inv.transform_vector3(dir));
        if let Some(hit) = mesh.raycast(o, d) {
            if best.map_or(true, |b| hit.t < b.t) {
                best = Some(Pick { object: e.id, t: hit.t, face: hit.face });
            }
        }
    }
    best
}
