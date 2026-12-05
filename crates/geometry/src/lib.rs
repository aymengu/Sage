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
pub mod boolean;
pub mod brush_stroke;
pub mod bench_scene;
pub mod crease_json;
pub mod curves;
pub mod detail;
pub mod edit_bridge;
pub mod edit_ops;
pub mod edit_visibility;
pub mod fast;
pub mod geometry_set;
pub mod join;
pub mod mesh;
pub mod normals;
pub mod obj;
pub mod path;
pub mod polygon2d;
pub mod proportional;
pub mod quad_sphere;
pub mod canvas;
pub mod raster;
pub mod region;
pub mod select;
pub mod slide_pick;
pub mod surface_slide;

pub use attribute::{AttrData, AttrError, AttrKind, AttributeSet};
pub use crease_json::{parse_crease_json, CreaseJsonError};
pub use curves::Curves;
pub use detail::{CLIP_MAX, DetailCopy, ClipHistory, ClipItem, Detail, DetailInfo, DetailPreview, PreviewFace, clips_from_json, clips_to_json};
pub use edit_ops::{EditMesh, MergeAt, SlideVert};
pub use geometry_set::GeometrySet;
pub use boolean::{bevel_edges, boolean, boolean_seam, BoolOp};
pub use join::{join, JoinPart, Joined};
pub use glam;
pub use mesh::{Mesh, MeshError, POSITION};
pub use quad_sphere::quad_sphere;
pub use obj::{parse_obj, place_on_ground, ObjError};
pub use region::Region;
pub use path::Pick;
pub use proportional::proportional_weights;
pub use select::{Picked, SelectMode, Selection};
