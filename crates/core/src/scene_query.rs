//! Questions about the evaluated scene that the viewport needs once it draws more than one mesh
//! (README step 6a (i)), answered headless: how big is the scene (Frame All / Frame Selected) and
//! which objects lie inside a screen rectangle (object box select). The UI supplies the
//! projection as a closure, so nothing here knows about a window, a camera type or a GPU.

use crate::eval::EvaluatedObject;
use crate::ids::ObjectId;
use forge_geometry::glam::Vec3;

/// The world-space box `(min, max)` around the mesh objects of `scene`, or around only those listed
/// in `only` when it is `Some`. Every vertex goes through the object's world matrix, so rotation,
/// scale and parents are exact (a rotated cube is not padded). Cameras, lights and empty meshes
/// have no extent and are skipped; non-finite vertices are ignored. `None` when nothing is left.
pub fn scene_bounds(scene: &[EvaluatedObject], only: Option<&[ObjectId]>) -> Option<(Vec3, Vec3)> {
    let mut out: Option<(Vec3, Vec3)> = None;
    for e in scene {
        if only.is_some_and(|ids| !ids.contains(&e.id)) {
            continue;
        }
        let Some(mesh) = e.geometry.mesh.as_ref() else { continue };
        for &p in mesh.positions() {
            let w = e.world.transform_point3(p);
            if !w.is_finite() {
                continue;
            }
            out = Some(match out {
                None => (w, w),
                Some((lo, hi)) => (lo.min(w), hi.max(w)),
            });
        }
    }
    out
}

/// The mesh objects with at least one vertex inside the screen rectangle spanned by corners `a`
/// and `b` (any order, edges included), in scene order. `project` maps a WORLD-space point to
/// screen space, or `None` when it cannot be shown (behind the camera): such vertices never count.
/// There is no occlusion test: an object behind another one is still picked, like Blender's
/// wireframe box select. NaN corners pick nothing.
pub fn objects_in_rect(
    scene: &[EvaluatedObject],
    project: impl Fn(Vec3) -> Option<[f32; 2]>,
    a: [f32; 2],
    b: [f32; 2],
) -> Vec<ObjectId> {
    if a.iter().chain(b.iter()).any(|v| v.is_nan()) {
        return Vec::new();
    }
    let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
    let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
    let inside = |s: [f32; 2]| s[0] >= x0 && s[0] <= x1 && s[1] >= y0 && s[1] <= y1;
    scene
        .iter()
        .filter(|e| {
            e.geometry.mesh.as_ref().is_some_and(|m| {
                m.positions().iter().any(|&p| {
                    let w = e.world.transform_point3(p);
                    w.is_finite() && project(w).is_some_and(|s| s[0].is_finite() && s[1].is_finite() && inside(s))
                })
            })
        })
        .map(|e| e.id)
        .collect()
}
