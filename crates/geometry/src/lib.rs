//! Geometry data model. No UI, no GPU, no document knowledge.
//!
//! Everything is "components of named attributes on domains". Sculpting,
//! modeling, hair and procedural nodes all read/write the same structures:
//!
//! * sculpt brush   -> writes `position` / `mask` on a mesh's point domain
//! * modeling op    -> changes mesh topology
//! * hair brush     -> writes attributes on a `Curves` component
//! * node           -> `GeometrySet -> GeometrySet`

pub mod attribute;
pub mod crease_json;
pub mod curves;
pub mod detail;
pub mod edit_bridge;
pub mod edit_ops;
pub mod endless;
pub mod geometry_set;
pub mod mesh;
pub mod normals;
pub mod obj;
pub mod path;
pub mod polygon2d;
pub mod quad_sphere;
pub mod raster;
pub mod region;
pub mod select;
pub mod slide_pick;
pub mod surface_slide;
pub mod test_world;

pub use attribute::{AttrData, AttrError, AttrKind, AttributeSet};
pub use crease_json::{parse_crease_json, CreaseJsonError};
pub use curves::Curves;
pub use detail::{CLIP_MAX, DetailCopy, ClipHistory, ClipItem, Detail, DetailInfo, DetailPreview, PreviewFace, clips_from_json, clips_to_json};
pub use edit_ops::{EditMesh, MergeAt, SlideVert};
pub use endless::{
    lattice_offset, surface_height, window_faces, window_points, world_height, world_height_filtered, world_horizon, world_window, WalkInput, Walker, WORLD_CELL, WORLD_FLOOR, WORLD_N, WORLD_UNI,
};
pub use geometry_set::GeometrySet;
pub use glam;
pub use mesh::{Mesh, MeshError, POSITION};
pub use quad_sphere::quad_sphere;
pub use obj::{parse_obj, place_on_ground, ObjError};
pub use region::Region;
pub use path::Pick;
pub use select::{Picked, SelectMode, Selection};
pub use test_world::{terrain_height, test_world};
