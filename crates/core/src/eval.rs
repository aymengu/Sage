//! The evaluation seam: original data in, evaluated data out.
//!
//! The renderer, picking and export consume *evaluated* geometry, never the
//! raw document. Today evaluation is a pass-through; this is exactly where the
//! dependency graph (modifier stacks, node trees, hair generation) plugs in
//! later without any caller changing.

use crate::document::{Document, ObjectKind};
use crate::ids::ObjectId;
use forge_geometry::GeometrySet;
use forge_geometry::glam::Mat4;

#[derive(Clone, Debug)]
pub struct EvaluatedObject {
    pub id: ObjectId,
    pub world: Mat4,
    pub geometry: GeometrySet,
}

pub fn evaluate_object(doc: &Document, id: ObjectId) -> Option<EvaluatedObject> {
    let obj = doc.object(id)?;
    let geometry = match &obj.kind {
        ObjectKind::Mesh(m) => GeometrySet::from_mesh(doc.mesh(*m)?.clone()),
        _ => GeometrySet::default(),
    };
    Some(EvaluatedObject { id, world: doc.world_matrix(id)?, geometry })
}

/// All visible objects, evaluated.
pub fn evaluate_scene(doc: &Document) -> Vec<EvaluatedObject> {
    doc.objects()
        .filter(|(_, o)| o.visible)
        .filter_map(|(id, _)| evaluate_object(doc, id))
        .collect()
}
