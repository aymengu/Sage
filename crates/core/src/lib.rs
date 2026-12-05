//! The headless heart of the program: the document, the ops that change it,
//! undo/redo history, and the evaluation seam. No gpui, no wgpu.
//!
//! Rule: **the UI never mutates `Document` directly.** Document mutators are
//! `pub(crate)`; the only way in is `Project::execute(op)`. That single rule
//! gives undo/redo, autosave, scripting and (later) collaboration for free.

pub mod animation;
pub mod discard;
pub mod document;
pub mod edit;
pub mod eval;
pub mod ids;
pub mod ops;
pub mod pick;
pub mod project;
pub mod recent;
pub mod scene_cache;
pub mod scene_query;
pub mod timeline;
pub mod tree;

pub use animation::Animation;
pub use discard::{DISCARD_WINDOW, DiscardGuard};
pub use document::{CameraData, Document, LightData, LoadError, Object, ObjectKind, Transform};
pub use edit::EditSession;
pub use eval::{EvaluatedObject, evaluate_object, evaluate_object_at, evaluate_scene, evaluate_scene_at};
pub use forge_geometry as geometry;
pub use ids::{MeshId, ObjectId};
pub use ops::{Op, OpError};
pub use pick::{Pick, pick_object};
pub use project::Project;
pub use recent::{RECENT_MAX, RecentFiles};
pub use scene_cache::SceneCache;
pub use scene_query::{objects_in_rect, scene_bounds};
pub use timeline::{Moved, Timeline};
pub use tree::{ancestors, can_parent, descendants, outliner_order, roots};
