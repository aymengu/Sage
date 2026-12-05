use crate::document::{CameraData, Document, LightData, LoadError, Object, ObjectKind, Transform};
use crate::ids::{MeshId, ObjectId};
use crate::ops::{AddMesh, AddObject, Batch, Op, OpError, RemoveObject, SetAnimation, SetMesh, SetParent, SetSelection, SetTransform, SetTransforms};
use forge_geometry::{EditMesh, Mesh};
use forge_geometry::glam::Vec3;
use std::sync::Arc;

struct Entry {
    label: String,
    /// Applying this undoes (or, on the redo stack, redoes) the step.
    inverse: Box<dyn Op>,
    /// The state ids of the document before and after the step (see `Project::is_dirty`).
    before: u64,
    after: u64,
}

struct Group {
    label: String,
    inverses: Vec<Box<dyn Op>>,
    before: u64,
    /// Objects moved by `set_transforms_live` since the last flush, each with the transform it had BEFORE the first
    /// of those moves. A drag sends the same K objects on every mouse event; keeping one inverse per object (not
    /// one per object per event) keeps the group's memory and its undo at O(K), not O(K * events).
    first_xf: std::collections::HashMap<ObjectId, Transform>,
    /// The ids of `first_xf` in the order they were first moved (so the inverse is deterministic).
    first_order: Vec<ObjectId>,
}

impl Group {
    /// Turn the remembered first transforms into ONE inverse op (put where the ops that follow in time will undo it).
    fn flush_xf(&mut self) {
        if self.first_order.is_empty() {
            return;
        }
        let items: Vec<(ObjectId, Transform)> = self.first_order.drain(..).filter_map(|id| self.first_xf.remove(&id).map(|t| (id, t))).collect();
        self.first_xf.clear();
        self.inverses.push(Box::new(SetTransforms { items }));
    }
}

/// Document + history. This is the only mutation entry point for the UI.
pub struct Project {
    doc: Document,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    group: Option<Group>,
    revision: u64,
    uid: u64,
    /// Names the exact state of the document: every executed step makes a new one, undo / redo go
    /// back to the ids the step recorded. Unlike `revision` (which only rises) it returns to an old
    /// value when undo returns to that state, which is what "unsaved changes" needs.
    state: u64,
    next_state: u64,
    saved: Option<u64>,
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Default for Project {
    fn default() -> Self {
        Self::from_document(Document::default())
    }
}

impl Project {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_document(doc: Document) -> Self {
        Self { doc, undo: vec![], redo: vec![], group: None, revision: 0, state: 0, next_state: 1, saved: Some(0), uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
    }

    /// Writes the document to `path` as JSON. The file appears whole or not at all: it is written to
    /// `<path>.tmp` first and renamed over `path`, so a crash mid-write cannot damage an older save.
    /// History is not saved (a loaded project starts with an empty undo stack). Meshes no object uses
    /// (left by delete / join / separate) are not written.
    pub fn save_file(&self, path: &std::path::Path) -> Result<(), LoadError> {
        // JSON has no NaN / infinity (they are written as `null`, which does not load): refuse instead of replacing a
        // good file with one that cannot be opened.
        if let Some(what) = self.doc.non_finite() {
            return Err(LoadError::Json(format!("{what} holds a number that is not finite; undo the last change and save again")));
        }
        let io = |e: std::io::Error| LoadError::Io(e.to_string());
        let json = self.doc.without_unused_meshes().to_json().map_err(|e| LoadError::Json(e.to_string()))?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(e)
        })
    }

    /// `save_file`, then mark the project clean. On an error nothing is marked.
    pub fn save_as(&mut self, path: &std::path::Path) -> Result<(), LoadError> {
        self.save_file(path)?;
        self.mark_saved();
        Ok(())
    }

    /// Reads and checks a project file (`Document::load_json`). An error means nothing was loaded.
    pub fn open_file(path: &std::path::Path) -> Result<Self, LoadError> {
        let text = std::fs::read_to_string(path).map_err(|e| LoadError::Io(e.to_string()))?;
        Ok(Self::from_document(Document::load_json(&text)?))
    }

    /// Camera + Cube + Light, mirroring the old hardcoded scene (`reset_scene`).
    pub fn default_scene() -> Self {
        let mut p = Self::new();
        let cam = p.new_object_id();
        let cube = p.new_object_id();
        let light = p.new_object_id();
        let mesh = p.new_mesh_id();

        let mut cam_obj = Object::new("Camera", ObjectKind::Camera(CameraData { fov_y_degrees: 39.6 }));
        cam_obj.transform = Transform::looking_at(Vec3::new(7.36, -6.93, 4.96), Vec3::ZERO, Vec3::Z);
        let cube_obj = Object::new("Cube", ObjectKind::Mesh(mesh));
        let mut light_obj = Object::new("Light", ObjectKind::Light(LightData { energy: 1000.0, color: [1.0; 3] }));
        light_obj.transform = Transform::from_translation(Vec3::new(4.08, 1.0, 5.9));

        p.begin_group("New Scene");
        let steps: Vec<Box<dyn Op>> = vec![
            Box::new(AddMesh { id: mesh, mesh: Arc::new(Mesh::cube(1.0)) }),
            Box::new(AddObject { id: cam, object: cam_obj }),
            Box::new(AddObject { id: cube, object: cube_obj }),
            Box::new(AddObject { id: light, object: light_obj }),
            Box::new(SetSelection { ids: vec![cube] }),
        ];
        for op in steps {
            p.execute_boxed("New Scene", op).expect("default scene is valid");
        }
        p.end_group();
        p.undo.clear(); // a fresh scene is not an undoable step
        p
    }

    // ---- reads ----
    pub fn doc(&self) -> &Document {
        &self.doc
    }
    /// Bumped on every document change (also on undo/redo). UI and caches
    /// compare this to know when to rebuild.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Unique per `Project` value in this process. With [`Project::revision`] it names one exact state
    /// of one project, so a cache cannot mistake a freshly opened project (revision 0 again) for the
    /// one it was built from.
    pub fn uid(&self) -> u64 {
        self.uid
    }

    // ---- id allocation (ids are never reused, so this needs no undo) ----
    pub fn new_object_id(&mut self) -> ObjectId {
        ObjectId(self.doc.alloc_id())
    }
    pub fn new_mesh_id(&mut self) -> MeshId {
        MeshId(self.doc.alloc_id())
    }

    // ---- executing ops ----
    pub fn execute<O: Op + 'static>(&mut self, label: &str, op: O) -> Result<(), OpError> {
        self.execute_boxed(label, Box::new(op))
    }

    pub fn execute_boxed(&mut self, label: &str, op: Box<dyn Op>) -> Result<(), OpError> {
        let inverse = op.apply(&mut self.doc)?;
        self.revision += 1;
        self.redo.clear();
        let (before, after) = (self.state, self.next_state);
        self.next_state += 1;
        self.state = after;
        match &mut self.group {
            Some(g) => {
                // Transforms remembered so far were changed BEFORE this op: their inverse goes before this one's.
                g.flush_xf();
                g.inverses.push(inverse);
            }
            None => self.undo.push(Entry { label: label.to_string(), inverse, before, after }),
        }
        Ok(())
    }

    /// Set the transform of many objects at once: what a G drag does on every mouse event. Inside a group the
    /// objects' first transforms are remembered once (see `Group::first_xf`), so a drag over K objects costs K per
    /// event and its undo step holds K entries however many events it had. Outside a group it is one undo step.
    /// All or nothing: a missing object refuses everything with nothing changed.
    pub fn set_transforms_live(&mut self, items: Vec<(ObjectId, Transform)>) -> Result<(), OpError> {
        if items.is_empty() {
            return Ok(());
        }
        if self.group.is_none() {
            return self.execute("Change", SetTransforms { items });
        }
        let old = SetTransforms { items }.apply_old(&mut self.doc)?;
        self.revision += 1;
        self.redo.clear();
        self.state = self.next_state;
        self.next_state += 1;
        let g = self.group.as_mut().expect("checked above");
        // A drag sends the same objects in the same order on every event: when the list is exactly the one already
        // remembered there is nothing new to record (and no hashing to pay for).
        if old.len() == g.first_order.len() && old.iter().zip(&g.first_order).all(|((id, _), seen)| id == seen) {
            return Ok(());
        }
        // The inverse holds what each object had just now; only the first value per object is kept.
        for (id, t) in old {
            if let std::collections::hash_map::Entry::Vacant(e) = g.first_xf.entry(id) {
                e.insert(t);
                g.first_order.push(id);
            }
        }
        Ok(())
    }

    /// Everything executed until `end_group` becomes ONE undo step. Use for a
    /// drag (many `SetTransform`s), a sculpt stroke, a multi-object edit.
    pub fn begin_group(&mut self, label: &str) {
        debug_assert!(self.group.is_none(), "groups do not nest");
        self.group = Some(Group { label: label.to_string(), inverses: vec![], before: self.state, first_xf: Default::default(), first_order: vec![] });
    }

    pub fn end_group(&mut self) {
        if let Some(mut g) = self.group.take() {
            g.flush_xf();
            if !g.inverses.is_empty() {
                g.inverses.reverse();
                self.undo.push(Entry { label: g.label, inverse: Box::new(Batch::new(g.inverses)), before: g.before, after: self.state });
            }
        }
    }

    /// Abort the group (e.g. Esc during a transform): roll everything back.
    pub fn cancel_group(&mut self) {
        if let Some(mut g) = self.group.take() {
            g.flush_xf();
            g.inverses.reverse();
            for inv in g.inverses {
                let _ = inv.apply(&mut self.doc);
            }
            self.state = g.before;
            self.revision += 1;
        }
    }

    // ---- history ----
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }
    /// True when the document differs from the last saved (or freshly opened / created) state. Undoing
    /// back to the saved state makes it clean again; a state that history no longer reaches (after
    /// `clear_history` or an undo that was dropped) stays dirty.
    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.state)
    }

    /// Call after the document was written somewhere (`save_as` does it): the current state is clean.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.state);
    }

    /// How many undo steps are kept.
    pub fn history_len(&self) -> usize {
        self.undo.len()
    }

    /// Drop the OLDEST undo step (and the meshes its inverse holds). For an owner that limits how far back undo goes
    /// (`Timeline`): without it every committed mesh edit stays in memory for the whole session.
    pub fn forget_oldest_undo(&mut self) {
        if !self.undo.is_empty() {
            self.undo.remove(0);
        }
    }

    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        debug_assert!(self.group.is_none(), "end or cancel the group before undo");
        let Some(e) = self.undo.pop() else { return false };
        match e.inverse.apply(&mut self.doc) {
            Ok(redo_op) => {
                self.redo.push(Entry { label: e.label, inverse: redo_op, before: e.before, after: e.after });
                self.state = e.before;
                self.revision += 1;
                true
            }
            Err(_) => false, // history out of sync with the document: drop the step
        }
    }

    pub fn redo(&mut self) -> bool {
        debug_assert!(self.group.is_none(), "end or cancel the group before redo");
        let Some(e) = self.redo.pop() else { return false };
        match e.inverse.apply(&mut self.doc) {
            Ok(undo_op) => {
                self.undo.push(Entry { label: e.label, inverse: undo_op, before: e.before, after: e.after });
                self.state = e.after;
                self.revision += 1;
                true
            }
            Err(_) => false,
        }
    }

    // ---- convenience commands (what the UI actually calls) ----

    /// Add a mesh + an object that uses it, as one undo step.
    pub fn add_mesh_object(&mut self, name: &str, mesh: Mesh) -> Result<ObjectId, OpError> {
        let (mid, oid) = (self.new_mesh_id(), self.new_object_id());
        self.execute(
            &format!("Add {name}"),
            Batch::new(vec![
                Box::new(AddMesh { id: mid, mesh: Arc::new(mesh) }),
                Box::new(AddObject { id: oid, object: Object::new(name, ObjectKind::Mesh(mid)) }),
                Box::new(SetSelection { ids: vec![oid] }),
            ]),
        )?;
        Ok(oid)
    }

    /// Add the default camera (the one of `default_scene`) as one undo step. Selection is untouched.
    pub fn add_default_camera(&mut self) -> Result<ObjectId, OpError> {
        let id = self.new_object_id();
        self.execute("Add Camera", AddObject { id, object: Object::default_camera() })?;
        Ok(id)
    }

    /// Add the default light (the one of `default_scene`) as one undo step. Selection is untouched.
    pub fn add_default_light(&mut self) -> Result<ObjectId, OpError> {
        let id = self.new_object_id();
        self.execute("Add Light", AddObject { id, object: Object::default_light() })?;
        Ok(id)
    }

    /// The mesh a mesh object shows.
    pub fn mesh_id_of(&self, object: ObjectId) -> Result<MeshId, OpError> {
        match &self.doc.object(object).ok_or(OpError::MissingObject(object))?.kind {
            ObjectKind::Mesh(m) => Ok(*m),
            _ => Err(OpError::NotAMesh(object)),
        }
    }

    /// Run a modeling edit (extrude, inset, bevel, loop cut, moving vertices, creases ...) on a mesh
    /// object as **one undo step**. `f` gets the mesh in its editing form ([`EditMesh`]) and returns
    /// whatever it wants handed back (usually the new vertices).
    ///
    /// All-or-nothing: if `f` refuses, or its result cannot be stored as a mesh, the document, the
    /// revision and the history are untouched. An edit that changes nothing is not a history step.
    /// Inside `begin_group` .. `end_group` the edit joins the group like any other op.
    pub fn edit_mesh<R>(&mut self, object: ObjectId, label: &str, f: impl FnOnce(&mut EditMesh) -> Result<R, String>) -> Result<R, OpError> {
        let id = self.mesh_id_of(object)?;
        let base = self.doc.mesh(id).ok_or(OpError::MissingMesh(id))?.clone();
        let mut edit = EditMesh::from_mesh(&base);
        let out = f(&mut edit).map_err(OpError::EditRefused)?;
        let mesh = edit.to_mesh(Some(&base)).map_err(OpError::InvalidMesh)?;
        if mesh != *base {
            self.execute(label, SetMesh { id, mesh: Arc::new(mesh) })?;
        }
        Ok(out)
    }

    /// The fast path of [`Project::edit_mesh`] for an edit that only MOVED points (a sculpt stroke): `pos` replaces the
    /// mesh's positions, everything else (faces, creases, loose edges, other attributes) is kept as it is, so nothing
    /// is converted to the editing form and back and no per-face `Vec` is built. One undo step; returns whether
    /// anything moved (no step otherwise). Refused with nothing changed when `pos` does not have one entry per point.
    pub fn set_mesh_positions(&mut self, object: ObjectId, label: &str, pos: &[[f32; 3]]) -> Result<bool, OpError> {
        let id = self.mesh_id_of(object)?;
        let base = self.doc.mesh(id).ok_or(OpError::MissingMesh(id))?;
        if pos.len() != base.point_count() {
            return Err(OpError::EditRefused(format!("{} positions for a mesh of {} points", pos.len(), base.point_count())));
        }
        // Same comparison as `edit_mesh`'s `mesh != *base` (f32 `==`), on the only part that can differ.
        if base.positions().iter().zip(pos).all(|(a, b)| a.to_array() == *b) {
            return Ok(false);
        }
        let mut mesh = (**base).clone();
        for (d, s) in mesh.positions_mut().iter_mut().zip(pos) {
            *d = forge_geometry::glam::Vec3::from_array(*s);
        }
        self.execute(label, SetMesh { id, mesh: Arc::new(mesh) })?;
        Ok(true)
    }

    /// Put `id` under `parent` (`None` = top level) **without moving it in the world**, as one undo
    /// step: a `SetParent` plus a `SetTransform` that compensates for the new parent's matrix (Blender's
    /// default; the bare `SetParent` op keeps the LOCAL transform instead). The base transform is
    /// compensated and the object's position keys are carried into the new parent's space in the same step.
    /// Refused with nothing changed when the move would be a cycle / a missing object (as `SetParent`) or
    /// when the new local matrix has a skew (`CannotKeepWorld`).
    pub fn reparent_keeping_world(&mut self, id: ObjectId, parent: Option<ObjectId>) -> Result<(), OpError> {
        let ops = self.keep_world_ops(id, parent)?;
        self.execute("Reparent", Batch::new(ops))
    }

    /// The ops of `reparent_keeping_world`, not yet executed, for a caller that runs them itself (the app's
    /// `Timeline` step with its own state, or a delete that first moves the children up). Same refusals.
    pub fn reparent_ops(&self, id: ObjectId, parent: Option<ObjectId>) -> Result<Vec<Box<dyn Op>>, OpError> {
        self.keep_world_ops(id, parent)
    }

    /// The ops of `reparent_keeping_world`, not yet executed (so `delete_selected` can put them in its own batch).
    fn keep_world_ops(&self, id: ObjectId, parent: Option<ObjectId>) -> Result<Vec<Box<dyn Op>>, OpError> {
        let world = self.doc.world_matrix(id).ok_or(OpError::MissingObject(id))?;
        let parent_world = match parent {
            Some(p) => self.doc.world_matrix(p).ok_or(OpError::MissingObject(p))?,
            None => forge_geometry::glam::Mat4::IDENTITY,
        };
        if parent_world.determinant().abs() < 1e-12 {
            return Err(OpError::CannotKeepWorld(id)); // a parent scaled to nothing cannot be undone
        }
        let local = parent_world.inverse() * world;
        let (scale, rotation, translation) = local.to_scale_rotation_translation();
        let t = Transform { translation, rotation, scale };
        // A skewed matrix does not survive being split into scale / rotation / translation: check by rebuilding it.
        if !local.abs_diff_eq(t.matrix(), 1e-3 * (1.0 + local.to_cols_array().iter().fold(0.0f32, |a, v| a.max(v.abs())))) {
            return Err(OpError::CannotKeepWorld(id));
        }
        let mut ops: Vec<Box<dyn Op>> = vec![Box::new(SetParent { id, parent }), Box::new(SetTransform { id, transform: t })];
        // Position keys are in the old parent's space: carry them into the new one so the animated
        // pose keeps its world place too.
        if let Some(anim) = self.doc.animation(id).filter(|a| !a.is_empty()) {
            let old_parent_world = match self.doc.object(id).and_then(|o| o.parent) {
                Some(op) => self.doc.world_matrix(op).ok_or(OpError::MissingObject(op))?,
                None => forge_geometry::glam::Mat4::IDENTITY,
            };
            let to_new = parent_world.inverse() * old_parent_world;
            ops.push(Box::new(SetAnimation { id, animation: Some(anim.map_positions(|v| to_new.transform_point3(v))) }));
        }
        Ok(ops)
    }

    /// Duplicate an object as one undo step (Shift+D). The copy gets a unique name (`Cube.001`), the
    /// same transform, visibility and parent, its own keyframes, and a mesh of its own (a new
    /// `MeshId` holding the same `Arc`, so it costs nothing until one of them is edited, and an edit
    /// of one never touches the other). Children
    /// are not duplicated. The copy becomes the selection. Refused with nothing changed for a
    /// missing object.
    pub fn duplicate_object(&mut self, id: ObjectId) -> Result<ObjectId, OpError> {
        let (mut ops, new_id) = self.duplicate_ops(id)?;
        ops.push(Box::new(SetSelection { ids: vec![new_id] }));
        self.execute("Duplicate", Batch::new(ops))?;
        Ok(new_id)
    }

    /// The ops that make the copy of `id` (as [`Project::duplicate_object`] describes it, without the
    /// selection change) and the copy's id. Nothing changes until the caller runs them: the app runs them
    /// through its `Timeline` so the step carries the app state too.
    pub fn duplicate_ops(&mut self, id: ObjectId) -> Result<(Vec<Box<dyn Op>>, ObjectId), OpError> {
        let source = self.doc.object(id).ok_or(OpError::MissingObject(id))?.clone();
        let animation = self.doc.animation(id).cloned();
        let mut object = source;
        object.name = self.doc.unique_name(&object.name);
        let new_id = self.new_object_id();
        let mut ops: Vec<Box<dyn Op>> = Vec::new();
        if let ObjectKind::Mesh(m) = &object.kind {
            let mesh = self.doc.mesh(*m).ok_or(OpError::MissingMesh(*m))?.clone();
            let new_mesh = self.new_mesh_id();
            object.kind = ObjectKind::Mesh(new_mesh);
            ops.push(Box::new(AddMesh { id: new_mesh, mesh }));
        }
        ops.push(Box::new(AddObject { id: new_id, object }));
        if animation.is_some() {
            ops.push(Box::new(SetAnimation { id: new_id, animation }));
        }
        Ok((ops, new_id))
    }

    /// The ops that copy every object in `ids` (as [`Project::duplicate_selected`] does, without the
    /// selection change) and the (original, copy) pairs, parents before children. Names stay unique inside
    /// the batch; a copy hangs under its parent's COPY when that parent is copied too, otherwise under the
    /// original parent. Nothing changes until the caller runs the ops.
    pub fn duplicate_ops_many(&mut self, ids: &[ObjectId]) -> Result<(Vec<Box<dyn Op>>, Vec<(ObjectId, ObjectId)>), OpError> {
        let mut ids: Vec<ObjectId> = ids.to_vec();
        ids.dedup();
        for id in &ids {
            self.doc.object(*id).ok_or(OpError::MissingObject(*id))?;
        }
        // Parents before children, so a copy's parent already exists when it is added.
        let depth = |doc: &Document, mut id: ObjectId| {
            let mut d = 0;
            while let Some(p) = doc.object(id).and_then(|o| o.parent) {
                d += 1;
                id = p;
            }
            d
        };
        ids.sort_by_cached_key(|id| depth(&self.doc, *id));
        let mut copy_of = std::collections::HashMap::new();
        let mut names = self.doc.name_pool();
        let mut ops: Vec<Box<dyn Op>> = Vec::with_capacity(ids.len() * 2);
        let mut made: Vec<(ObjectId, ObjectId)> = Vec::with_capacity(ids.len());
        copy_of.reserve(ids.len());
        for id in ids {
            let mut object = self.doc.object(id).expect("checked above").clone();
            let animation = self.doc.animation(id).cloned();
            object.name = names.unique(&object.name);
            if let Some(p) = object.parent {
                if let Some(pc) = copy_of.get(&p) {
                    object.parent = Some(*pc);
                }
            }
            let new_id = self.new_object_id();
            if let ObjectKind::Mesh(m) = &object.kind {
                let mesh = self.doc.mesh(*m).ok_or(OpError::MissingMesh(*m))?.clone();
                let new_mesh = self.new_mesh_id();
                object.kind = ObjectKind::Mesh(new_mesh);
                ops.push(Box::new(AddMesh { id: new_mesh, mesh }));
            }
            ops.push(Box::new(AddObject { id: new_id, object }));
            if animation.is_some() {
                ops.push(Box::new(SetAnimation { id: new_id, animation }));
            }
            copy_of.insert(id, new_id);
            made.push((id, new_id));
        }
        Ok((ops, made))
    }

    /// Duplicate every selected object as one undo step (Shift+D on a selection). Each copy is made
    /// like [`Project::duplicate_object`]; names stay unique inside the batch; when an object and its
    /// parent are both selected the copy hangs under the parent's COPY (the group keeps its shape),
    /// otherwise under the original parent. The copies become the selection. An empty selection is
    /// `Ok(vec![])` and no step. All-or-nothing.
    pub fn duplicate_selected(&mut self) -> Result<Vec<ObjectId>, OpError> {
        let mut ids: Vec<ObjectId> = self.doc.selection().to_vec();
        ids.dedup();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        for id in &ids {
            self.doc.object(*id).ok_or(OpError::MissingObject(*id))?;
        }
        let (mut ops, pairs) = self.duplicate_ops_many(&ids)?;
        let made: Vec<ObjectId> = pairs.iter().map(|(_, copy)| *copy).collect();
        ops.push(Box::new(SetSelection { ids: made.clone() }));
        self.execute("Duplicate", Batch::new(ops))?;
        Ok(made)
    }

    /// Join (Ctrl J): merge the mesh objects `others` into the mesh object `active` as ONE undo step.
    /// Every joined mesh keeps its place in the world: its vertices are carried into `active`'s local
    /// space through the two world matrices (base transforms, not an animated pose), creases come
    /// along, and the joined objects (with their keys) are removed. `active` keeps its name,
    /// transform, parent and keys; its mesh gets the new topology, so attributes such as a sculpt
    /// mask are dropped. The selection becomes `active`. An empty `others` is a no-op (no step).
    /// Refused with nothing changed for a missing object or one that is not a mesh (`NotAMesh`),
    /// `active` listed in `others`, an `active` scaled to nothing (`CannotKeepWorld`), and when an
    /// object that stays in the scene is a child of a joined one (`HasChildren`: unparent or reparent
    /// it first; `active` itself counts as staying).
    pub fn join_objects(&mut self, active: ObjectId, others: &[ObjectId]) -> Result<(), OpError> {
        let active_mesh = self.mesh_id_of(active)?;
        let mut ids: Vec<ObjectId> = vec![];
        for &o in others {
            if o == active {
                return Err(OpError::EditRefused("Join: the active object cannot be joined into itself".into()));
            }
            self.mesh_id_of(o)?;
            if !ids.contains(&o) {
                ids.push(o);
            }
        }
        if ids.is_empty() {
            return Ok(());
        }
        for (id, obj) in self.doc.objects() {
            if let Some(parent) = obj.parent {
                if ids.contains(&parent) && !ids.contains(&id) {
                    return Err(OpError::HasChildren(parent));
                }
            }
        }
        let active_world = self.doc.world_matrix(active).ok_or(OpError::MissingObject(active))?;
        if active_world.determinant().abs() < 1e-12 {
            return Err(OpError::CannotKeepWorld(active));
        }
        let to_active = active_world.inverse();
        let base = self.doc.mesh(active_mesh).ok_or(OpError::MissingMesh(active_mesh))?.clone();
        let mut edit = EditMesh::from_mesh(&base);
        for &o in &ids {
            let mid = self.mesh_id_of(o)?;
            let other = EditMesh::from_mesh(self.doc.mesh(mid).ok_or(OpError::MissingMesh(mid))?);
            let m = to_active * self.doc.world_matrix(o).ok_or(OpError::MissingObject(o))?;
            let offset = edit.pos.len();
            edit.pos.extend(other.pos.iter().map(|p| m.transform_point3(Vec3::from_array(*p)).to_array()));
            edit.faces.extend(other.faces.iter().map(|f| f.iter().map(|v| v + offset).collect::<Vec<usize>>()));
            for ((a, b), c) in &other.creases {
                edit.creases.insert((a + offset, b + offset), *c);
            }
            for (a, b) in &other.loose {
                edit.loose.insert((a + offset, b + offset));
            }
        }
        let mesh = edit.to_mesh(Some(&base)).map_err(OpError::InvalidMesh)?;
        // Children that are being joined go first (RemoveObject refuses a parent that still has children).
        let mut order = ids.clone();
        order.sort_by_key(|id| std::cmp::Reverse(self.depth_of(*id)));
        let mut ops: Vec<Box<dyn Op>> = vec![Box::new(SetMesh { id: active_mesh, mesh: Arc::new(mesh) })];
        ops.extend(order.into_iter().map(|id| Box::new(RemoveObject { id }) as Box<dyn Op>));
        ops.push(Box::new(SetSelection { ids: vec![active] }));
        self.execute("Join", Batch::new(ops))
    }

    /// `join_objects` with the document's selection: everything selected except `active` joins it.
    pub fn join_selected(&mut self, active: ObjectId) -> Result<(), OpError> {
        let others: Vec<ObjectId> = self.doc.selection().iter().copied().filter(|id| *id != active).collect();
        self.join_objects(active, &others)
    }

    fn depth_of(&self, mut id: ObjectId) -> usize {
        let mut n = 0;
        while let Some(p) = self.doc.object(id).and_then(|o| o.parent) {
            n += 1;
            id = p;
            if n > 10_000 {
                break;
            }
        }
        n
    }

    /// Add an empty object (no geometry; a handle to parent things to) at `at`, as one undo step. The
    /// name is made unique (`Empty`, `Empty.001`, ...). The new object becomes the selection.
    pub fn add_empty(&mut self, name: &str, at: Vec3) -> Result<ObjectId, OpError> {
        let id = self.new_object_id();
        let mut object = Object::new(self.doc.unique_name(name), ObjectKind::Empty);
        object.transform = Transform::from_translation(at);
        self.execute("Add Empty", Batch::new(vec![Box::new(AddObject { id, object }), Box::new(SetSelection { ids: vec![id] })]))?;
        Ok(id)
    }

    /// Group (Blender: Ctrl P to a new empty): make a new empty at the average world position of
    /// `ids` and parent them to it WITHOUT moving anything, as ONE undo step. Only the top-most objects
    /// of `ids` are reparented (an object whose ancestor is also in `ids` keeps its own parent), and
    /// their position keys are carried into the empty's space. The empty is named `name` (made unique)
    /// and becomes the selection; it is a top-level object. Ids that do not exist or repeat are ignored;
    /// an empty list is no step and returns `Ok(None)`. Refused with nothing changed when a child would
    /// need a skew (`CannotKeepWorld`, as `reparent_keeping_world`).
    pub fn group_objects(&mut self, ids: &[ObjectId], name: &str) -> Result<Option<ObjectId>, OpError> {
        let mut set: Vec<ObjectId> = Vec::new();
        for &id in ids {
            if self.doc.object(id).is_some() && !set.contains(&id) {
                set.push(id);
            }
        }
        let top: Vec<ObjectId> = set.iter().copied().filter(|id| !crate::tree::ancestors(&self.doc, *id).iter().any(|a| set.contains(a))).collect();
        if top.is_empty() {
            return Ok(None);
        }
        let mut centre = Vec3::ZERO;
        for &id in &top {
            let w = self.doc.world_matrix(id).ok_or(OpError::MissingObject(id))?;
            centre += w.transform_point3(Vec3::ZERO);
        }
        centre /= top.len() as f32;
        let empty_id = self.new_object_id();
        let mut object = Object::new(self.doc.unique_name(name), ObjectKind::Empty);
        let e = forge_geometry::glam::Mat4::from_translation(centre);
        object.transform = Transform::from_translation(centre);
        let mut ops: Vec<Box<dyn Op>> = vec![Box::new(AddObject { id: empty_id, object })];
        let to_new = e.inverse();
        for &id in &top {
            let world = self.doc.world_matrix(id).ok_or(OpError::MissingObject(id))?;
            let local = to_new * world;
            let (scale, rotation, translation) = local.to_scale_rotation_translation();
            let t = Transform { translation, rotation, scale };
            let tol = 1e-3 * (1.0 + local.to_cols_array().iter().fold(0.0f32, |a, v| a.max(v.abs())));
            if !local.abs_diff_eq(t.matrix(), tol) {
                return Err(OpError::CannotKeepWorld(id));
            }
            ops.push(Box::new(SetParent { id, parent: Some(empty_id) }));
            ops.push(Box::new(SetTransform { id, transform: t }));
            if let Some(anim) = self.doc.animation(id).filter(|a| !a.is_empty()) {
                let old_parent_world = match self.doc.object(id).and_then(|o| o.parent) {
                    Some(op) => self.doc.world_matrix(op).ok_or(OpError::MissingObject(op))?,
                    None => forge_geometry::glam::Mat4::IDENTITY,
                };
                let m = to_new * old_parent_world;
                ops.push(Box::new(SetAnimation { id, animation: Some(anim.map_positions(|v| m.transform_point3(v))) }));
            }
        }
        ops.push(Box::new(SetSelection { ids: vec![empty_id] }));
        self.execute("Group", Batch::new(ops))?;
        Ok(Some(empty_id))
    }

    /// Clear Parent (Alt+P, "keep transform"): take each object of `ids` out of its parent without moving
    /// it in the world, as ONE undo step (`Clear Parent`). Objects that have no parent, repeat, or do
    /// not exist are ignored; nothing left to do is no step. Refused with nothing changed when an object
    /// would need a skew (`CannotKeepWorld`, as `reparent_keeping_world`).
    pub fn clear_parent(&mut self, ids: &[ObjectId]) -> Result<(), OpError> {
        let mut todo: Vec<ObjectId> = Vec::new();
        for &id in ids {
            if self.doc.object(id).is_some_and(|o| o.parent.is_some()) && !todo.contains(&id) {
                todo.push(id);
            }
        }
        if todo.is_empty() {
            return Ok(());
        }
        let mut ops: Vec<Box<dyn Op>> = Vec::new();
        for id in todo {
            ops.extend(self.keep_world_ops(id, None)?);
        }
        self.execute("Clear Parent", Batch::new(ops))
    }

    /// Ungroup: remove the empty `id` and move its children up to the empty's own parent (or the top
    /// level) without moving them in the world, as ONE undo step (`Ungroup`; the inverse of
    /// `group_objects`). Refused with nothing changed: a missing object, an object that is not an empty
    /// (`EditRefused`), a skewing child (`CannotKeepWorld`). The selection becomes the former children.
    pub fn ungroup(&mut self, id: ObjectId) -> Result<(), OpError> {
        let obj = self.doc.object(id).ok_or(OpError::MissingObject(id))?;
        if !matches!(obj.kind, ObjectKind::Empty) {
            return Err(OpError::EditRefused("Ungroup: only an empty can be ungrouped".into()));
        }
        let up = obj.parent;
        let kids = self.doc.children_of(id);
        let mut ops: Vec<Box<dyn Op>> = Vec::new();
        for &k in &kids {
            ops.extend(self.keep_world_ops(k, up)?);
        }
        ops.push(Box::new(RemoveObject { id }));
        ops.push(Box::new(SetSelection { ids: kids }));
        self.execute("Ungroup", Batch::new(ops))
    }

    /// Separate by Loose Parts (P): split a mesh object into one object per connected piece, as ONE
    /// undo step. Pieces are groups of faces that share vertices; the piece holding the lowest face
    /// stays in `id` (together with vertices no face uses), every other piece becomes a new object
    /// (`Name.001`, ...) with the same transform, visibility, parent, role `Normal` and a copy of the
    /// keys, in the order of their lowest face. Children stay with `id`. Creases follow their edges.
    /// The selection becomes `id` plus the new objects. Returns the new ids; a mesh that is one piece
    /// is no step and returns an empty list. Refused with nothing changed: `NotAMesh` / missing object.
    pub fn separate_loose_parts(&mut self, id: ObjectId) -> Result<Vec<ObjectId>, OpError> {
        let mesh_id = self.mesh_id_of(id)?;
        let source = self.doc.object(id).ok_or(OpError::MissingObject(id))?.clone();
        let base = self.doc.mesh(mesh_id).ok_or(OpError::MissingMesh(mesh_id))?.clone();
        let edit = EditMesh::from_mesh(&base);
        let n = edit.pos.len();
        let mut root: Vec<usize> = (0..n).collect();
        fn find(root: &mut [usize], mut v: usize) -> usize {
            while root[v] != v {
                root[v] = root[root[v]];
                v = root[v];
            }
            v
        }
        for f in &edit.faces {
            for w in f.windows(2) {
                let (a, b) = (find(&mut root, w[0]), find(&mut root, w[1]));
                if a != b {
                    root[a.max(b)] = a.min(b);
                }
            }
        }
        // Pieces in order of their lowest face.
        let mut pieces: Vec<usize> = Vec::new();
        let mut face_piece: Vec<usize> = Vec::with_capacity(edit.faces.len());
        for f in &edit.faces {
            let r = find(&mut root, f[0]);
            let k = match pieces.iter().position(|&p| p == r) {
                Some(k) => k,
                None => {
                    pieces.push(r);
                    pieces.len() - 1
                }
            };
            face_piece.push(k);
        }
        if pieces.len() < 2 {
            return Ok(Vec::new());
        }
        let build = |keep: &dyn Fn(usize) -> bool| -> EditMesh {
            let mut map = vec![usize::MAX; n];
            let mut out = edit.clone();
            out.pos.clear();
            out.faces.clear();
            out.creases.clear();
            out.loose.clear();
            let faces: Vec<&Vec<usize>> = edit.faces.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, f)| f).collect();
            for f in &faces {
                for &v in f.iter() {
                    if map[v] == usize::MAX {
                        map[v] = usize::MAX - 1; // mark used
                    }
                }
            }
            let mut next = 0;
            for v in 0..n {
                if map[v] == usize::MAX - 1 {
                    map[v] = next;
                    next += 1;
                    out.pos.push(edit.pos[v]);
                }
            }
            out.faces = faces.iter().map(|f| f.iter().map(|&v| map[v]).collect()).collect();
            for ((a, b), c) in &edit.creases {
                if map[*a] < usize::MAX - 1 && map[*b] < usize::MAX - 1 {
                    out.creases.insert((map[*a].min(map[*b]), map[*a].max(map[*b])), *c);
                }
            }
            // A loose edge goes with the piece that holds both its ends.
            for (a, b) in &edit.loose {
                if map[*a] < usize::MAX - 1 && map[*b] < usize::MAX - 1 {
                    out.loose.insert((map[*a].min(map[*b]), map[*a].max(map[*b])));
                }
            }
            out
        };
        // The original keeps piece 0 plus every vertex no face uses.
        let used: std::collections::BTreeSet<usize> = edit.faces.iter().flatten().copied().collect();
        let mut first = build(&|i| face_piece[i] == 0);
        // Where each old point sits in `first` (the points of piece 0 in order, then the ones no face uses).
        let in_first: std::collections::BTreeSet<usize> = edit.faces.iter().enumerate().filter(|(i, _)| face_piece[*i] == 0).flat_map(|(_, f)| f.iter().copied()).collect();
        let mut map0 = vec![usize::MAX; n];
        for (k, v) in in_first.iter().enumerate() {
            map0[*v] = k;
        }
        for v in 0..n {
            if !used.contains(&v) {
                first.pos.push(edit.pos[v]);
                map0[v] = first.pos.len() - 1;
            }
        }
        first.loose = edit.loose.iter().filter(|(a, b)| map0[*a] != usize::MAX && map0[*b] != usize::MAX).map(|(a, b)| (map0[*a].min(map0[*b]), map0[*a].max(map0[*b]))).collect();
        let animation = self.doc.animation(id).cloned();
        let mut ops: Vec<Box<dyn Op>> = vec![Box::new(SetMesh { id: mesh_id, mesh: Arc::new(first.to_mesh(Some(&base)).map_err(OpError::InvalidMesh)?) })];
        let mut made: Vec<ObjectId> = Vec::new();
        let mut names = self.doc.name_pool();
        for k in 1..pieces.len() {
            let piece = build(&|i| face_piece[i] == k);
            let mesh = piece.to_mesh(None).map_err(OpError::InvalidMesh)?;
            let new_mesh = self.new_mesh_id();
            let new_id = self.new_object_id();
            let mut object = source.clone();
            object.name = names.unique(&source.name);
            object.kind = ObjectKind::Mesh(new_mesh);
            ops.push(Box::new(AddMesh { id: new_mesh, mesh: Arc::new(mesh) }));
            ops.push(Box::new(AddObject { id: new_id, object }));
            if animation.is_some() {
                ops.push(Box::new(SetAnimation { id: new_id, animation: animation.clone() }));
            }
            made.push(new_id);
        }
        let mut sel = vec![id];
        sel.extend(made.iter().copied());
        ops.push(Box::new(SetSelection { ids: sel }));
        self.execute("Separate", Batch::new(ops))?;
        Ok(made)
    }

    /// Set Origin to Geometry: move the object's origin to the centre of its mesh's bounding box, as
    /// ONE undo step. Nothing moves in the world: the vertices shift by the opposite amount, the
    /// object's translation moves by the same offset through its own rotation and scale, and children
    /// (local transforms and position keys) are carried so they keep their place too. An already
    /// centred mesh (within 1e-6) is no step. Refused with nothing changed: `NotAMesh`, an empty mesh
    /// (`EditRefused`), an object with keyframes (`EditRefused`), a transform scaled to nothing or a
    /// child that would need a skew (`CannotKeepWorld`).
    pub fn set_origin_to_geometry(&mut self, id: ObjectId) -> Result<(), OpError> {
        let mesh_id = self.mesh_id_of(id)?;
        let t = self.doc.object(id).ok_or(OpError::MissingObject(id))?.transform;
        let base = self.doc.mesh(mesh_id).ok_or(OpError::MissingMesh(mesh_id))?.clone();
        let mut edit = EditMesh::from_mesh(&base);
        if edit.pos.is_empty() {
            return Err(OpError::EditRefused("Set Origin: the mesh is empty".into()));
        }
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for p in &edit.pos {
            let v = Vec3::from_array(*p);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let c = (lo + hi) * 0.5;
        if c.length() < 1e-6 {
            return Ok(());
        }
        if self.doc.animation(id).is_some_and(|a| !a.is_empty()) {
            return Err(OpError::EditRefused("Set Origin: the object has keyframes".into()));
        }
        let m = t.matrix();
        if m.determinant().abs() < 1e-12 {
            return Err(OpError::CannotKeepWorld(id));
        }
        for p in edit.pos.iter_mut() {
            *p = (Vec3::from_array(*p) - c).to_array();
        }
        let mesh = edit.to_mesh(Some(&base)).map_err(OpError::InvalidMesh)?;
        let shift = forge_geometry::glam::Mat4::from_translation(c);
        let (scale, rotation, translation) = (m * shift).to_scale_rotation_translation();
        let mut ops: Vec<Box<dyn Op>> = vec![
            Box::new(SetMesh { id: mesh_id, mesh: Arc::new(mesh) }),
            Box::new(SetTransform { id, transform: Transform { translation, rotation, scale } }),
        ];
        let back = forge_geometry::glam::Mat4::from_translation(-c);
        let children: Vec<(ObjectId, Transform)> = self.doc.objects().filter(|(_, o)| o.parent == Some(id)).map(|(k, o)| (k, o.transform)).collect();
        for (k, kt) in children {
            let local = back * kt.matrix();
            let (scale, rotation, translation) = local.to_scale_rotation_translation();
            let nt = Transform { translation, rotation, scale };
            let tol = 1e-3 * (1.0 + local.to_cols_array().iter().fold(0.0f32, |a, v| a.max(v.abs())));
            if !local.abs_diff_eq(nt.matrix(), tol) {
                return Err(OpError::CannotKeepWorld(k));
            }
            ops.push(Box::new(SetTransform { id: k, transform: nt }));
            if let Some(anim) = self.doc.animation(k).filter(|a| !a.is_empty()) {
                ops.push(Box::new(SetAnimation { id: k, animation: Some(anim.map_positions(|v| v - c)) }));
            }
        }
        self.execute("Set Origin", Batch::new(ops))
    }

    /// Apply Transform (Ctrl A): bake the object's base transform (location, rotation, scale) into
    /// its mesh and reset the transform to identity, as ONE undo step. The object does not move in the
    /// world (the vertices carry the transform), its children do not move either (their local
    /// transforms and position keys are carried into the new space), and a mirroring scale flips the
    /// face winding so the surface still faces outward. Topology is unchanged (attributes such as a
    /// sculpt mask stay). An identity transform is no step. Refused with nothing changed: not a mesh
    /// (`NotAMesh`), a transform scaled to nothing or a child that would need a skew
    /// (`CannotKeepWorld`), and an object with keyframes (`EditRefused`: its keys are in the old space).
    pub fn apply_transform(&mut self, id: ObjectId) -> Result<(), OpError> {
        let mesh_id = self.mesh_id_of(id)?;
        let t = self.doc.object(id).ok_or(OpError::MissingObject(id))?.transform;
        if t == Transform::IDENTITY {
            return Ok(());
        }
        if self.doc.animation(id).is_some_and(|a| !a.is_empty()) {
            return Err(OpError::EditRefused("Apply Transform: the object has keyframes".into()));
        }
        let m = t.matrix();
        if m.determinant().abs() < 1e-12 {
            return Err(OpError::CannotKeepWorld(id));
        }
        let base = self.doc.mesh(mesh_id).ok_or(OpError::MissingMesh(mesh_id))?.clone();
        let mut edit = EditMesh::from_mesh(&base);
        for p in edit.pos.iter_mut() {
            *p = m.transform_point3(Vec3::from_array(*p)).to_array();
        }
        if m.determinant() < 0.0 {
            for f in edit.faces.iter_mut() {
                f.reverse();
            }
        }
        let mesh = edit.to_mesh(Some(&base)).map_err(OpError::InvalidMesh)?;
        let mut ops: Vec<Box<dyn Op>> = vec![
            Box::new(SetMesh { id: mesh_id, mesh: Arc::new(mesh) }),
            Box::new(SetTransform { id, transform: Transform::IDENTITY }),
        ];
        let children: Vec<(ObjectId, Transform)> = self.doc.objects().filter(|(_, o)| o.parent == Some(id)).map(|(c, o)| (c, o.transform)).collect();
        for (c, ct) in children {
            let local = m * ct.matrix();
            let (scale, rotation, translation) = local.to_scale_rotation_translation();
            let nt = Transform { translation, rotation, scale };
            let tol = 1e-3 * (1.0 + local.to_cols_array().iter().fold(0.0f32, |a, v| a.max(v.abs())));
            if !local.abs_diff_eq(nt.matrix(), tol) {
                return Err(OpError::CannotKeepWorld(c));
            }
            ops.push(Box::new(SetTransform { id: c, transform: nt }));
            if let Some(anim) = self.doc.animation(c).filter(|a| !a.is_empty()) {
                ops.push(Box::new(SetAnimation { id: c, animation: Some(anim.map_positions(|v| m.transform_point3(v))) }));
            }
        }
        self.execute("Apply Transform", Batch::new(ops))
    }

    /// Delete the selected objects as one undo step (all-or-nothing).
    ///
    /// Parents and children may be selected in any order: the deepest go first, so a selected parent
    /// and its selected child never block each other. A child that is NOT selected survives its deleted
    /// parent: it moves up to the nearest surviving ancestor (or to the top level) **without moving in
    /// the world**, as in Blender (same rules as `reparent_keeping_world`, including its keys and its
    /// refusal: a skew that cannot be kept refuses the whole delete with nothing changed). Selected ids
    /// that no longer exist are ignored; an empty selection is no step.
    pub fn delete_selected(&mut self) -> Result<(), OpError> {
        let mut doomed: Vec<ObjectId> = Vec::new();
        for id in self.doc.selection().iter().copied() {
            if self.doc.object(id).is_some() && !doomed.contains(&id) {
                doomed.push(id);
            }
        }
        if doomed.is_empty() {
            return Ok(());
        }
        // Survivors whose parent is going: they move to the nearest surviving ancestor.
        let mut ops: Vec<Box<dyn Op>> = Vec::new();
        for (id, obj) in self.doc.objects() {
            if doomed.contains(&id) {
                continue;
            }
            let Some(mut up) = obj.parent else { continue };
            if !doomed.contains(&up) {
                continue;
            }
            let new_parent = loop {
                if !doomed.contains(&up) {
                    break Some(up);
                }
                match self.doc.object(up).and_then(|o| o.parent) {
                    Some(next) => up = next,
                    None => break None,
                }
            };
            ops.extend(self.keep_world_ops(id, new_parent)?);
        }
        doomed.sort_by_key(|id| std::cmp::Reverse(self.depth_of(*id)));
        ops.extend(doomed.into_iter().map(|id| Box::new(RemoveObject { id }) as Box<dyn Op>));
        self.execute("Delete", Batch::new(ops))
    }
}
