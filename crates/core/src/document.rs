use crate::ids::{MeshId, ObjectId};
use forge_geometry::Mesh;
use forge_geometry::glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const FORMAT_VERSION: u32 = 1;
const MAX_HIERARCHY_DEPTH: usize = 1024;

/// Rotation is a quaternion. The UI converts to/from Euler for display
/// (this replaces the loose `rot: V3` / `scl: V3` fields in the old code).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Self { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE };

    pub fn from_translation(t: Vec3) -> Self {
        Self { translation: t, ..Self::IDENTITY }
    }

    /// Place at `eye`, oriented to look at `target` (camera -Z forward).
    pub fn looking_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let cam_to_world = Mat4::look_at_rh(eye, target, up).inverse();
        let (_, rotation, translation) = cam_to_world.to_scale_rotation_translation();
        Self { translation, rotation, scale: Vec3::ONE }
    }

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraData {
    pub fov_y_degrees: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightData {
    pub energy: f32,
    pub color: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ObjectKind {
    Empty,
    Mesh(MeshId),
    Camera(CameraData),
    Light(LightData),
    // later: Curves(CurvesId), Armature, Volume, ...
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub name: String,
    pub kind: ObjectKind,
    pub transform: Transform,
    pub visible: bool,
    pub parent: Option<ObjectId>,
}

impl Object {
    pub fn new(name: impl Into<String>, kind: ObjectKind) -> Self {
        Self { name: name.into(), kind, transform: Transform::IDENTITY, visible: true, parent: None }
    }
}

/// The saved scene. Fields are private: reads are public, writes are
/// `pub(crate)` and only reachable through `Op`s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    format_version: u32,
    next_id: u64,
    objects: BTreeMap<ObjectId, Object>,
    meshes: BTreeMap<MeshId, Arc<Mesh>>,
    selection: Vec<ObjectId>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            next_id: 1,
            objects: BTreeMap::new(),
            meshes: BTreeMap::new(),
            selection: Vec::new(),
        }
    }
}

impl Document {
    // ---- reads (public) ----
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.get(&id)
    }
    pub fn objects(&self) -> impl Iterator<Item = (ObjectId, &Object)> {
        self.objects.iter().map(|(id, o)| (*id, o))
    }
    pub fn mesh(&self, id: MeshId) -> Option<&Arc<Mesh>> {
        self.meshes.get(&id)
    }
    pub fn selection(&self) -> &[ObjectId] {
        &self.selection
    }
    pub fn children_of(&self, id: ObjectId) -> Vec<ObjectId> {
        self.objects().filter(|(_, o)| o.parent == Some(id)).map(|(i, _)| i).collect()
    }

    /// Product of transforms up the parent chain. `None` if the id is unknown
    /// or the hierarchy is broken/cyclic.
    pub fn world_matrix(&self, id: ObjectId) -> Option<Mat4> {
        let mut m = Mat4::IDENTITY;
        let mut cur = id;
        for _ in 0..MAX_HIERARCHY_DEPTH {
            let o = self.objects.get(&cur)?;
            m = o.transform.matrix() * m;
            match o.parent {
                Some(p) => cur = p,
                None => return Some(m),
            }
        }
        None
    }

    // ---- persistence ----
    // JSON while the format is moving (diffable, debuggable). Swap the codec
    // for a binary one at release; `format_version` is for migrations.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
    pub fn format_version(&self) -> u32 {
        self.format_version
    }

    // ---- writes (crate-private: reachable only via Ops) ----
    pub(crate) fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub(crate) fn object_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.objects.get_mut(&id)
    }
    pub(crate) fn insert_object(&mut self, id: ObjectId, o: Object) {
        self.objects.insert(id, o);
    }
    pub(crate) fn remove_object(&mut self, id: ObjectId) -> Option<Object> {
        self.objects.remove(&id)
    }
    pub(crate) fn insert_mesh(&mut self, id: MeshId, m: Arc<Mesh>) -> Option<Arc<Mesh>> {
        self.meshes.insert(id, m)
    }
    pub(crate) fn remove_mesh(&mut self, id: MeshId) -> Option<Arc<Mesh>> {
        self.meshes.remove(&id)
    }
    pub(crate) fn set_selection(&mut self, ids: Vec<ObjectId>) {
        self.selection = ids;
    }
}
