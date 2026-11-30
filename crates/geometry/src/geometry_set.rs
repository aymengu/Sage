use crate::{Curves, Mesh};
use std::sync::Arc;

/// What flows between nodes and into the renderer. Components are `Arc`ed so
/// passing geometry through a node that doesn't touch it is free
/// (copy-on-write via `Arc::make_mut`).
#[derive(Clone, Debug, Default)]
pub struct GeometrySet {
    pub mesh: Option<Arc<Mesh>>,
    pub curves: Option<Arc<Curves>>,
    // later: points, volume, instances
}

impl GeometrySet {
    pub fn from_mesh(mesh: Arc<Mesh>) -> Self {
        Self { mesh: Some(mesh), ..Self::default() }
    }
    pub fn is_empty(&self) -> bool {
        self.mesh.is_none() && self.curves.is_none()
    }
}
