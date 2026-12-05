use crate::animation::Animation;
use crate::ids::{MeshId, ObjectId};
use forge_geometry::{Mesh, MeshError};
use forge_geometry::glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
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

    /// Blender-style XYZ Euler angles in radians: rotate about X first, then Y, then Z (the matrix
    /// is `Rz * Ry * Rx`). This is the convention of the app's `rotv`, so a prototype `rot: [f32; 3]`
    /// converts without changing what is drawn.
    pub fn rotation_from_euler_xyz(euler: Vec3) -> Quat {
        Quat::from_euler(EulerRot::ZYX, euler.z, euler.y, euler.x)
    }

    /// The Euler angles (radians, XYZ order as above) of `rotation`. Angles are not unique: this
    /// returns one set that gives the same rotation (round-trip through the quaternion, not the angles).
    pub fn euler_xyz(&self) -> Vec3 {
        let (z, y, x) = self.rotation.to_euler(EulerRot::ZYX);
        Vec3::new(x, y, z)
    }

    /// Where a point in WORLD space lies in the space this object's translation is measured in: the
    /// parent's local space (`parent` = the parent's world matrix), or the world itself for a top-level object.
    pub fn world_point_to_parent(parent: Option<Mat4>, p: Vec3) -> Vec3 {
        parent.map_or(p, |m| m.inverse().transform_point3(p))
    }

    /// The same for a direction (a drag step): the parent's turn and scale are undone, its position is not used.
    pub fn world_dir_to_parent(parent: Option<Mat4>, d: Vec3) -> Vec3 {
        parent.map_or(d, |m| m.inverse().transform_vector3(d))
    }

    /// This transform after turning the object by `angle` radians about the WORLD direction `axis`, around
    /// its own origin (what R with an axis key does). `parent` is the parent's world matrix. The result is
    /// still relative to the parent, so a child of a turned parent rotates about the axis you see, and a
    /// top-level object gets exactly `axis` turned into its rotation. Scale and translation are kept.
    pub fn rotated_in_world(&self, parent: Option<Mat4>, axis: Vec3, angle: f32) -> Self {
        let q_par = parent.map_or(Quat::IDENTITY, |m| m.to_scale_rotation_translation().1);
        let q_par = if q_par.is_finite() { q_par.normalize() } else { Quat::IDENTITY };
        let turn = Quat::from_axis_angle(axis.normalize_or_zero(), angle);
        let rotation = (q_par.inverse() * turn * q_par * self.rotation).normalize();
        Self { rotation, ..*self }
    }

    /// A transform from the three parts the prototype keeps apart (position, Euler rotation, scale).
    pub fn from_trs_euler(translation: Vec3, euler: Vec3, scale: Vec3) -> Self {
        Self { translation, rotation: Self::rotation_from_euler_xyz(euler), scale }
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

/// Why a project file was refused. Nothing is half-loaded: the caller keeps what it had.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// The file could not be read or written.
    Io(String),
    /// The text is not a document.
    Json(String),
    /// Written by a newer version of the program.
    NewerVersion { found: u32, supported: u32 },
    BadMesh { mesh: MeshId, error: MeshError },
    MissingMesh { object: ObjectId, mesh: MeshId },
    MissingParent { object: ObjectId, parent: ObjectId },
    /// A parent cycle (or a chain deeper than the hierarchy limit) through this object.
    BrokenHierarchy(ObjectId),
    /// An id is at or above the counter, so a new id could collide with it.
    IdCounterTooLow { next_id: u64, highest: u64 },
    AnimationForMissingObject(ObjectId),
    SelectionMissing(ObjectId),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "file error: {e}"),
            Self::Json(e) => write!(f, "not a project file: {e}"),
            Self::NewerVersion { found, supported } => write!(f, "saved by a newer version (format {found}, this one reads up to {supported})"),
            Self::BadMesh { mesh, error } => write!(f, "mesh {} is damaged: {error}", mesh.0),
            Self::MissingMesh { object, mesh } => write!(f, "object {} uses mesh {} which is not in the file", object.0, mesh.0),
            Self::MissingParent { object, parent } => write!(f, "object {} has parent {} which is not in the file", object.0, parent.0),
            Self::BrokenHierarchy(o) => write!(f, "object {} is part of a parent cycle", o.0),
            Self::IdCounterTooLow { next_id, highest } => write!(f, "id {highest} is in use but the id counter is only {next_id}"),
            Self::AnimationForMissingObject(o) => write!(f, "keyframes for object {} which is not in the file", o.0),
            Self::SelectionMissing(o) => write!(f, "object {} is selected but not in the file", o.0),
        }
    }
}

impl std::error::Error for LoadError {}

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

    /// The camera of the default scene (what `Project::add_default_camera` adds). A plain value, so a
    /// caller that deleted its camera can put a new one back with `AddObject` inside any step.
    pub fn default_camera() -> Self {
        let mut object = Self::new("Camera", ObjectKind::Camera(CameraData { fov_y_degrees: 39.6 }));
        object.transform = Transform::looking_at(Vec3::new(7.36, -6.93, 4.96), Vec3::ZERO, Vec3::Z);
        object
    }

    /// The light of the default scene (what `Project::add_default_light` adds).
    pub fn default_light() -> Self {
        let mut object = Self::new("Light", ObjectKind::Light(LightData { energy: 1000.0, color: [1.0; 3] }));
        object.transform = Transform::from_translation(Vec3::new(4.08, 1.0, 5.9));
        object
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
    /// Keyframes per object. Files from before animation existed load with none.
    #[serde(default)]
    animation: BTreeMap<ObjectId, Animation>,
    /// How many objects have each id as their parent. Derived from `objects`, never saved (rebuilt by `from_json`),
    /// kept in step by `insert_object` / `remove_object` / `set_parent`, so "does this object have children?" is one
    /// lookup instead of a scan of every object (removing K copies was K full scans).
    #[serde(skip)]
    child_counts: ChildCounts,
}

/// The derived child counts of a [`Document`]; two documents are equal when their saved parts are.
#[derive(Clone, Debug, Default)]
struct ChildCounts(HashMap<ObjectId, u32>);

impl PartialEq for ChildCounts {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl ChildCounts {
    fn add(&mut self, parent: Option<ObjectId>) {
        if let Some(p) = parent {
            *self.0.entry(p).or_insert(0) += 1;
        }
    }
    fn sub(&mut self, parent: Option<ObjectId>) {
        if let Some(p) = parent {
            if let Some(c) = self.0.get_mut(&p) {
                *c -= 1;
                if *c == 0 {
                    self.0.remove(&p);
                }
            }
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            next_id: 1,
            objects: BTreeMap::new(),
            meshes: BTreeMap::new(),
            selection: Vec::new(),
            animation: BTreeMap::new(),
            child_counts: ChildCounts::default(),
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
    /// Meshes no object uses: what is left behind by delete, join and separate (the ops keep them so
    /// undo can bring the object back).
    pub fn unused_meshes(&self) -> Vec<MeshId> {
        let used: std::collections::BTreeSet<MeshId> = self
            .objects
            .values()
            .filter_map(|o| match o.kind {
                ObjectKind::Mesh(m) => Some(m),
                _ => None,
            })
            .collect();
        self.meshes.keys().copied().filter(|m| !used.contains(m)).collect()
    }
    /// A copy without the unused meshes (cheap: meshes are shared `Arc`s). This is what a project file
    /// stores, so deleted objects do not make files grow; ids are never reused, so nothing else changes.
    pub fn without_unused_meshes(&self) -> Document {
        let mut out = self.clone();
        for m in self.unused_meshes() {
            out.meshes.remove(&m);
        }
        out
    }
    /// A name no object uses yet, Blender style: `Cube` -> `Cube.001` -> `Cube.002`. A trailing
    /// `.NNN` on `base` is dropped first, so duplicating `Cube.001` gives `Cube.002`, not `Cube.001.001`.
    /// The name `base` itself is returned when it is free.
    pub fn unique_name(&self, base: &str) -> String {
        self.unique_name_avoiding(base, &[])
    }

    /// [`Document::unique_name`] that also avoids `extra` (names about to be added in the same step).
    pub fn unique_name_avoiding(&self, base: &str, extra: &[String]) -> String {
        let taken = |n: &str| self.objects().any(|(_, o)| o.name == n) || extra.iter().any(|e| e == n);
        if !taken(base) {
            return base.to_string();
        }
        let stem = match base.rsplit_once('.') {
            Some((stem, tail)) if tail.len() == 3 && tail.bytes().all(|b| b.is_ascii_digit()) => stem,
            _ => base,
        };
        (1u32..).map(|i| format!("{stem}.{i:03}")).find(|n| !taken(n)).expect("u32 range is not exhausted")
    }
    /// Names for a whole batch of new objects (Shift+D on a selection, Separate): the taken names are collected
    /// once. [`Document::unique_name_avoiding`] rescans every object for every candidate name, which made
    /// naming K copies cost about K^3 (1000 copies 1.6 s, 3000 copies 40 s).
    pub fn name_pool(&self) -> NamePool {
        NamePool { taken: self.objects().map(|(_, o)| o.name.clone()).collect(), next: HashMap::new() }
    }

    pub fn animation(&self, id: ObjectId) -> Option<&Animation> {
        self.animation.get(&id)
    }
    pub fn selection(&self) -> &[ObjectId] {
        &self.selection
    }
    /// Does any object have `id` as its parent? One lookup (see `child_counts`).
    pub fn has_children(&self, id: ObjectId) -> bool {
        self.child_counts.0.contains_key(&id)
    }

    pub fn children_of(&self, id: ObjectId) -> Vec<ObjectId> {
        self.objects().filter(|(_, o)| o.parent == Some(id)).map(|(i, _)| i).collect()
    }

    /// Product of transforms up the parent chain. `None` if the id is unknown
    /// or the hierarchy is broken/cyclic.
    pub fn world_matrix(&self, id: ObjectId) -> Option<Mat4> {
        self.world_matrix_with(id, |_, o| o.transform)
    }

    /// The transform of `id` at `frame`: its base transform with the animated position (if it has
    /// position keys) in place of the base one. Evaluated, not stored.
    pub fn pose_at(&self, id: ObjectId, frame: i32) -> Option<Transform> {
        let o = self.objects.get(&id)?;
        let mut t = o.transform;
        if let Some(p) = self.animation.get(&id).and_then(|a| a.sample_position(frame)) {
            t.translation = p;
        }
        Some(t)
    }

    /// `world_matrix` with every object (parents too) at its pose for `frame`.
    pub fn world_matrix_at(&self, id: ObjectId, frame: i32) -> Option<Mat4> {
        self.world_matrix_with(id, |i, _| self.pose_at(i, frame).unwrap_or_default())
    }

    fn world_matrix_with(&self, id: ObjectId, transform: impl Fn(ObjectId, &Object) -> Transform) -> Option<Mat4> {
        let mut m = Mat4::IDENTITY;
        let mut cur = id;
        for _ in 0..MAX_HIERARCHY_DEPTH {
            let o = self.objects.get(&cur)?;
            m = transform(cur, o).matrix() * m;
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
        let mut doc: Self = serde_json::from_str(s)?;
        doc.child_counts = ChildCounts::default();
        for o in doc.objects.values() {
            doc.child_counts.add(o.parent);
        }
        Ok(doc)
    }
    pub fn format_version(&self) -> u32 {
        self.format_version
    }

    /// Parses AND checks a saved document: this is the door for files. `from_json` only parses, and a
    /// parsed document can still break the rules the ops keep (see `validate`).
    pub fn load_json(s: &str) -> Result<Self, LoadError> {
        let doc = Self::from_json(s).map_err(|e| LoadError::Json(e.to_string()))?;
        doc.validate()?;
        Ok(doc)
    }

    /// Does this document keep the invariants every op preserves? Documents built through ops always
    /// do; one read from a file may not (damaged, hand-edited, written by a newer version). Checks:
    /// the format is not newer than this build, every mesh is self-consistent, every mesh object has
    /// its mesh, every parent exists and the hierarchy has no cycle, every id (objects, meshes, keys,
    /// selection) is below `next_id` (ids are never reused), and nothing animated or selected is missing.
    pub fn validate(&self) -> Result<(), LoadError> {
        if self.format_version > FORMAT_VERSION {
            return Err(LoadError::NewerVersion { found: self.format_version, supported: FORMAT_VERSION });
        }
        for (id, mesh) in &self.meshes {
            mesh.validate().map_err(|error| LoadError::BadMesh { mesh: *id, error })?;
        }
        for (id, o) in &self.objects {
            if let ObjectKind::Mesh(m) = &o.kind {
                if !self.meshes.contains_key(m) {
                    return Err(LoadError::MissingMesh { object: *id, mesh: *m });
                }
            }
            if let Some(p) = o.parent {
                if !self.objects.contains_key(&p) {
                    return Err(LoadError::MissingParent { object: *id, parent: p });
                }
            }
        }
        for id in self.objects.keys() {
            if self.world_matrix(*id).is_none() {
                return Err(LoadError::BrokenHierarchy(*id));
            }
        }
        let highest = self
            .objects
            .keys()
            .map(|i| i.0)
            .chain(self.meshes.keys().map(|i| i.0))
            .chain(self.animation.keys().map(|i| i.0))
            .chain(self.selection.iter().map(|i| i.0))
            .max();
        if let Some(h) = highest {
            if h >= self.next_id {
                return Err(LoadError::IdCounterTooLow { next_id: self.next_id, highest: h });
            }
        }
        if let Some(id) = self.animation.keys().find(|i| !self.objects.contains_key(i)) {
            return Err(LoadError::AnimationForMissingObject(*id));
        }
        if let Some(id) = self.selection.iter().find(|i| !self.objects.contains_key(i)) {
            return Err(LoadError::SelectionMissing(*id));
        }
        Ok(())
    }

    /// The first thing holding a NaN or infinity, if any (such a document cannot be saved as JSON and read back).
    pub fn non_finite(&self) -> Option<String> {
        for o in self.objects.values() {
            let t = &o.transform;
            let kind_ok = match &o.kind {
                ObjectKind::Camera(c) => c.fov_y_degrees.is_finite(),
                ObjectKind::Light(l) => l.energy.is_finite() && l.color.iter().all(|c| c.is_finite()),
                _ => true,
            };
            if !(t.translation.is_finite() && t.rotation.is_finite() && t.scale.is_finite() && kind_ok) {
                return Some(format!("object {}", o.name));
            }
        }
        if self.animation.values().any(|a| a.position_keys().any(|(_, p)| !p.is_finite())) {
            return Some("a keyframe".into());
        }
        // Only meshes some object uses are written.
        let used = self.objects.values().filter_map(|o| match &o.kind {
            ObjectKind::Mesh(m) => self.meshes.get(m).map(|mesh| (o, mesh)),
            _ => None,
        });
        for (o, mesh) in used {
            if mesh.positions().iter().any(|p| !p.is_finite()) {
                return Some(format!("the mesh of {}", o.name));
            }
        }
        None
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
        self.child_counts.add(o.parent);
        if let Some(old) = self.objects.insert(id, o) {
            self.child_counts.sub(old.parent);
        }
    }
    pub(crate) fn remove_object(&mut self, id: ObjectId) -> Option<Object> {
        let o = self.objects.remove(&id)?;
        self.child_counts.sub(o.parent);
        Some(o)
    }
    /// Change an object's parent (no checks: `SetParent` does them) and return the old one.
    pub(crate) fn set_parent(&mut self, id: ObjectId, parent: Option<ObjectId>) -> Option<Option<ObjectId>> {
        let o = self.objects.get_mut(&id)?;
        let old = std::mem::replace(&mut o.parent, parent);
        self.child_counts.sub(old);
        self.child_counts.add(parent);
        Some(old)
    }
    pub(crate) fn insert_mesh(&mut self, id: MeshId, m: Arc<Mesh>) -> Option<Arc<Mesh>> {
        self.meshes.insert(id, m)
    }
    pub(crate) fn remove_mesh(&mut self, id: MeshId) -> Option<Arc<Mesh>> {
        self.meshes.remove(&id)
    }
    /// Set (`Some`) or remove (`None`) one position key; an object left with no keys has no entry.
    pub(crate) fn set_position_key(&mut self, id: ObjectId, frame: i32, value: Option<Vec3>) -> Option<Vec3> {
        let anim = self.animation.entry(id).or_default();
        let old = anim.set_position_key(frame, value);
        if anim.is_empty() {
            self.animation.remove(&id);
        }
        old
    }
    pub(crate) fn set_animation(&mut self, id: ObjectId, animation: Option<Animation>) -> Option<Animation> {
        match animation {
            Some(a) if !a.is_empty() => self.animation.insert(id, a),
            _ => self.animation.remove(&id),
        }
    }
    pub(crate) fn set_selection(&mut self, ids: Vec<ObjectId>) {
        self.selection = ids;
    }
}

/// The names taken by the document and by the batch being built; see [`Document::name_pool`].
pub struct NamePool {
    taken: HashSet<String>,
    /// Per stem, the first `.NNN` number that may still be free (every lower one is taken: names are only added).
    next: HashMap<String, u32>,
}

impl NamePool {
    /// Same answer as [`Document::unique_name_avoiding`] with the batch's earlier names as `extra`: `base` when it
    /// is free, else `stem.001`, `stem.002`... (the lowest free number), and the name is taken from then on.
    pub fn unique(&mut self, base: &str) -> String {
        if !self.taken.contains(base) {
            self.taken.insert(base.to_string());
            return base.to_string();
        }
        let stem = match base.rsplit_once('.') {
            Some((stem, tail)) if tail.len() == 3 && tail.bytes().all(|b| b.is_ascii_digit()) => stem,
            _ => base,
        };
        let start = self.next.get(stem).copied().unwrap_or(1);
        let (i, name) = (start..).map(|i| (i, format!("{stem}.{i:03}"))).find(|(_, n)| !self.taken.contains(n)).expect("u32 range is not exhausted");
        self.next.insert(stem.to_string(), i + 1);
        self.taken.insert(name.clone());
        name
    }
}
