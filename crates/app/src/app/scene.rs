//! Scene state, the single undo timeline and save/load. Object transforms, keyframes, visibility and
//! existence (delete / add) and the Test world flag (`ObjectRole`) are document state; `Snap` keeps the
//! object selection and which document object each slot names (README What next 0b).
//!
//! **Undo has one timeline** (`Blender.tl`, `forge_core::Timeline`): a step is app state (`Snap`),
//! a committed mesh edit in the `Project`, or both. Mesh tools change `ed.mesh` freely and call
//! `commit_edit` once when they finish; object-level changes are document ops run through `exec_step`
//! (one step) or `begin_xf` / `live_xf` (one step for a whole drag).

use crate::prelude::*;

/// The built-in object as a mesh (also what Add puts back after it was deleted): a quad sphere, a cube
/// with two subdivision levels applied and every point pushed onto the sphere of radius 1 (98 points, 96 quads).
fn cube_mesh() -> forge_geometry::Mesh {
    forge_geometry::quad_sphere(1.0, 2).to_mesh(None).expect("the built-in quad sphere is a valid mesh")
}

/// The built-in scene as a document of three objects (camera, cube, light, the order of the app's
/// fixed slots), and the edit session opened on the cube. `Blender.objs` names the three objects.
pub(crate) fn cube_project() -> (Project, EditSession, Vec<ObjectId>) {
    let mesh = cube_mesh();
    let mut proj = Project::new();
    let cam = proj.add_default_camera().expect("an empty project accepts the camera");
    let cube_id = proj.add_mesh_object("Sphere", mesh).expect("the camera does not block the sphere");
    let light = proj.add_default_light().expect("the light is a plain object");
    proj.clear_history();
    let ed = EditSession::open(&proj, cube_id).expect("the cube is a mesh object");
    (proj, ed, vec![cam, cube_id, light])
}

impl Blender {
    // ── object transforms live in the document (What next 0b-app step 3) ──
    // Reads go through these three. The position is the POSE at the current frame (base transform
    // with the keyframes applied, `Document::pose_at`); rotation and scale are the cube's base.
    /// Does slot `i` have an object in the document? Delete removes it, Add puts a NEW one (new id).
    pub(crate) fn exists(&self, i: usize) -> bool {
        self.proj.doc().object(self.objs[i]).is_some()
    }

    /// The name of slot `i` as the document has it (step 6a: names are document data, so a rename or
    /// a file with other names shows up). A deleted slot falls back to its default name.
    pub(crate) fn obj_name(&self, i: usize) -> String {
        self.proj.doc().object(self.objs[i]).map_or_else(|| NAMES[i].to_string(), |o| o.name.clone())
    }

    /// Give slot `i` a new name as ONE undo step (`SetName`). An empty or unchanged name is not a step.
    pub(crate) fn rename_slot(&mut self, i: usize, name: String) {
        if name.is_empty() || !self.exists(i) || self.obj_name(i) == name {
            return;
        }
        let id = self.objs[i];
        self.exec_step("Rename", Box::new(forge_core::ops::SetName { id, name }));
    }

    /// Where the scene camera is: its position, or the default one when the camera was deleted (so the
    /// camera view and the render preview keep a sane eye).
    pub(crate) fn cam_pos(&self) -> V3 {
        if self.exists(0) { self.obj_pos(0) } else { CAMP }
    }

    /// Position of slot `i` (0 camera, 1 cube, 2 light) at the current frame.
    pub(crate) fn obj_pos(&self, i: usize) -> V3 {
        self.proj.doc().pose_at(self.objs[i], self.frame).map_or([0.0; 3], |t| t.translation.to_array())
    }

    /// Euler rotation (radians) of the cube; the camera and the light have none yet.
    pub(crate) fn cube_rot(&self) -> V3 {
        self.proj.doc().object(self.objs[self.mesh_slot]).map_or([0.0; 3], |o| o.transform.euler_xyz().to_array())
    }

    /// Scale of the cube; the camera and the light have none yet.
    pub(crate) fn cube_scl(&self) -> V3 {
        self.proj.doc().object(self.objs[self.mesh_slot]).map_or([1.0; 3], |o| o.transform.scale.to_array())
    }

    /// The base (not animated) transform of slot `i`.
    fn base_xf(&self, i: usize) -> Transform {
        self.proj.doc().object(self.objs[i]).map(|o| o.transform).unwrap_or_default()
    }

    /// The base position of slot `i` (what a drag changes; the pose may differ when it has keys).
    pub(crate) fn base_pos(&self, i: usize) -> V3 {
        self.base_xf(i).translation.to_array()
    }

    /// `SetTransform` for slot `i` with the given parts replaced. Rotation and scale only apply to the
    /// cube; the camera keeps the rotation it was created with.
    pub(crate) fn xf_op(&self, i: usize, pos: Option<V3>, rot: Option<V3>, scl: Option<V3>) -> Box<dyn Op> {
        let mut t = self.base_xf(i);
        if let Some(p) = pos {
            t.translation = Vec3::from(p);
        }
        if rot.is_some() || scl.is_some() {
            let euler = rot.map_or(t.euler_xyz(), Vec3::from);
            t = Transform::from_trs_euler(t.translation, euler, scl.map_or(t.scale, Vec3::from));
        }
        Box::new(SetTransform { id: self.objs[i], transform: t })
    }

    /// How many slots there are. Still three (camera, cube, light: what `NAMES`, `new_slot_ops` and the
    /// `i == 1` special cases assume); every loop over the slots asks this instead of writing `3`.
    pub(crate) fn nslots(&self) -> usize {
        self.objs.len()
    }

    /// Is slot `i` a mesh object of the document right now (not a camera, a light, or deleted)?
    pub(crate) fn is_mesh(&self, i: usize) -> bool {
        self.objs.get(i).and_then(|id| self.proj.doc().object(*id)).is_some_and(|o| matches!(o.kind, ObjectKind::Mesh(_)))
    }

    /// The slot that names document object `id`, if the list has it.
    pub(crate) fn slot_of(&self, id: ObjectId) -> Option<usize> {
        self.objs.iter().position(|o| *o == id)
    }

    /// Select slot `s` (or nothing). Selecting a mesh makes it the ACTIVE mesh (`mesh_slot`): the edit
    /// session, the gizmo, G / R / S and the Properties editor all work on it. Every place that picks
    /// an object goes through here so the active mesh always follows the selection.
    pub(crate) fn select_slot(&mut self, s: Option<usize>) {
        if let Some(i) = s {
            if self.is_mesh(i) && i != self.mesh_slot {
                self.activate_mesh(i);
            }
        }
        self.sel = s;
    }

    /// Make mesh slot `i` the one the edit session works on. A running tool is finished and an
    /// uncommitted working copy becomes its own undo step first, so nothing of the old mesh is lost.
    fn activate_mesh(&mut self, i: usize) {
        self.modal_end(true);
        if self.exists(self.mesh_slot) && self.ed.is_dirty(&self.proj) {
            self.commit_edit("Edit", None);
        }
        self.mesh_slot = i;
        self.retarget_edit();
    }

    /// Add Cube: a NEW mesh object at `at`, appended to the list (any number of them), named `Cube`,
    /// `Cube.001`, ..., selected and made the active mesh. ONE undo step; undo removes it again.
    pub(crate) fn add_mesh(&mut self, at: V3) {
        let (id, mid) = (self.proj.new_object_id(), self.proj.new_mesh_id());
        let name = self.proj.doc().unique_name("Cube");
        let mut object = Object::new(&name, ObjectKind::Mesh(mid));
        object.transform.translation = Vec3::from(at);
        let ops: Vec<Box<dyn Op>> = vec![Box::new(AddMesh { id: mid, mesh: Arc::new(forge_geometry::Mesh::cube(1.0)) }), Box::new(AddObject { id, object })];
        let before = self.snapshot();
        match self.tl.execute(&mut self.proj, "Add Cube", Box::new(Batch::new(ops)), Some(before)) {
            Ok(()) => {
                self.objs.push(id);
                let i = self.objs.len() - 1;
                self.select_slot(Some(i));
                self.say(format!("{name} added"));
            }
            Err(e) => self.say(format!("Add Cube: {e}")),
        }
    }

    /// Is slot `i` hidden (the document's `visible` flag is off)?
    pub(crate) fn is_hidden(&self, i: usize) -> bool {
        !self.proj.doc().object(self.objs[i]).is_none_or(|o| o.visible)
    }

    /// Show / hide slots as ONE undo step; `want(i)` is `Some(visible)` for the slots to change.
    /// Slots that already are as wanted are skipped; no change, no step. Call it BEFORE changing the
    /// selection in the same action, so the step records the state from before.
    pub(crate) fn set_visible(&mut self, label: &str, want: impl Fn(usize) -> Option<bool>) {
        let ops: Vec<Box<dyn Op>> = (0..self.nslots())
            .filter_map(|i| {
                let v = want(i)?;
                // A deleted slot has no object to show or hide (an op on it would refuse the whole step).
                (self.exists(i) && self.is_hidden(i) == v).then(|| Box::new(SetVisible { id: self.objs[i], visible: v }) as Box<dyn Op>)
            })
            .collect();
        if !ops.is_empty() {
            self.exec_step(label, Box::new(Batch::new(ops)));
        }
    }

    /// Make slot `i` visible inside the open group (`Timeline::begin`).
    pub(crate) fn live_show(&mut self, i: usize) {
        let op = Box::new(SetVisible { id: self.objs[i], visible: true });
        if let Err(e) = self.tl.live(&mut self.proj, op) {
            self.say(format!("Show: {e}"));
        }
    }

    /// Give slot `i` a role inside the open group (`Timeline::begin`); the Test world is the cube
    /// slot's `ObjectRole::EndlessWorld`. A deleted slot has no object to change.
    pub(crate) fn live_role(&mut self, i: usize, role: ObjectRole) {
        if !self.exists(i) {
            return;
        }
        if let Err(e) = self.tl.live(&mut self.proj, Box::new(SetRole { id: self.objs[i], role })) {
            self.say(format!("Role: {e}"));
        }
    }

    /// Start an undoable object change whose ops follow often (a drag): see `Timeline::begin`.
    pub(crate) fn begin_xf(&mut self, label: &str) {
        let before = self.snapshot();
        self.tl.begin(&mut self.proj, label, before);
    }

    /// Send a transform change into the open group (or as its own step when none is open).
    pub(crate) fn live_xf(&mut self, i: usize, pos: Option<V3>, rot: Option<V3>, scl: Option<V3>) {
        let op = self.xf_op(i, pos, rot, scl);
        if let Err(e) = self.tl.live(&mut self.proj, op) {
            self.say(format!("Transform: {e}"));
        }
    }

    /// One undo step: the document `op` together with the app state from before it.
    pub(crate) fn exec_step(&mut self, label: &str, op: Box<dyn Op>) {
        let before = self.snapshot();
        if let Err(e) = self.tl.execute(&mut self.proj, label, op, Some(before)) {
            self.say(format!("{label}: {e}"));
        }
    }

    pub(crate) fn set_frame(&mut self, f: i32) {
        self.frame = f.clamp(1, 250);
    }

    // ── undo / redo / scene ──
    pub(crate) fn snapshot(&self) -> Snap {
        Snap { objs: self.objs.clone(), sel: self.sel, mesh_slot: self.mesh_slot }
    }

    /// Leaving the Test world (undo, open): its camera sits at walking height, which would be inside the
    /// restored object, so the view from before the world comes back. `was` is `world()` from BEFORE the
    /// history moved: the flag is the document's now, so it is already the new value when this runs.
    fn leave_world_view(&mut self, was: bool) {
        if was && !self.world() {
            if let Some(v) = self.wld.view_before.clone() {
                self.view = v;
            }
        }
    }

    pub(crate) fn apply_snap(&mut self, s: Snap) {
        self.objs = s.objs;
        self.sel = s.sel;
        self.mesh_slot = s.mesh_slot;
        // Undo / redo of a delete + add moves the cube slot to another object: edit that one.
        self.retarget_edit();
    }

    /// Point the edit session at the cube slot's current object. The id changes when the cube is
    /// deleted and added again (and back with undo / redo); the session is cheap to rebuild. When the
    /// slot's object does not exist the session is left alone and reports `exists() == false`.
    pub(crate) fn retarget_edit(&mut self) {
        let want = self.objs[self.mesh_slot];
        if self.ed.object() != Some(want) {
            if let Ok(ed) = EditSession::open(&self.proj, want) {
                self.ed = ed;
            }
        }
    }

    /// The ops that give slot `i` a NEW object (a default camera or light, or the plain cube, at `at`)
    /// and the id it will have. Nothing changes until the ops run; the caller then sets `objs[i]`.
    fn new_slot_ops(&mut self, i: usize, at: Option<V3>) -> (Vec<Box<dyn Op>>, ObjectId) {
        let id = self.proj.new_object_id();
        let mut ops: Vec<Box<dyn Op>> = vec![];
        let mut object = match i {
            0 => Object::default_camera(),
            2 => Object::default_light(),
            _ => {
                let mid = self.proj.new_mesh_id();
                ops.push(Box::new(AddMesh { id: mid, mesh: Arc::new(cube_mesh()) }));
                Object::new("Cube", ObjectKind::Mesh(mid))
            }
        };
        if let Some(p) = at {
            object.transform.translation = Vec3::from(p);
        }
        ops.push(Box::new(AddObject { id, object }));
        (ops, id)
    }

    /// Give each slot in `want` that has no object a new one, as ONE undo step. Slots that exist are
    /// skipped; nothing to add means no step. Returns the slots added (empty on error, which is said).
    /// The cube goes to `at`; the camera and the light start at their defaults.
    pub(crate) fn add_slots(&mut self, label: &str, want: impl Fn(usize) -> bool, at: Option<V3>) -> Vec<usize> {
        let mut ops: Vec<Box<dyn Op>> = vec![];
        let mut ids = self.objs.clone();
        let mut added = vec![];
        let missing: Vec<usize> = (0..self.nslots()).filter(|i| want(*i) && !self.exists(*i)).collect();
        for i in missing {
            let (o, id) = self.new_slot_ops(i, if i == SLOT_CUBE { at } else { None });
            ops.extend(o);
            ids[i] = id;
            added.push(i);
        }
        if added.is_empty() {
            return added;
        }
        let before = self.snapshot();
        match self.tl.execute(&mut self.proj, label, Box::new(Batch::new(ops)), Some(before)) {
            Ok(()) => {
                self.objs = ids;
                self.retarget_edit();
            }
            Err(e) => {
                self.say(format!("{label}: {e}"));
                added.clear();
            }
        }
        added
    }

    /// Inside an open group (`Timeline::begin`): give slot `i` an object when it has none (Test world
    /// and import work on the cube, which may have been deleted).
    pub(crate) fn live_add(&mut self, i: usize) {
        if self.exists(i) {
            return;
        }
        let (ops, id) = self.new_slot_ops(i, None);
        match self.tl.live(&mut self.proj, Box::new(Batch::new(ops))) {
            Ok(()) => {
                self.objs[i] = id;
                self.retarget_edit();
            }
            Err(e) => self.say(format!("Add {}: {e}", NAMES[i])),
        }
    }

    /// Delete the selected object as ONE undo step (`RemoveObject`; undo puts it back under the same
    /// id, keyframes included).
    pub(crate) fn delete_slot(&mut self, i: usize) {
        let before = self.snapshot();
        let name = self.obj_name(i); // read before the object leaves the document
        // Children move up to the deleted object's parent without moving in the world (RemoveObject refuses a parent).
        let id = self.objs[i];
        let up = self.proj.doc().object(id).and_then(|o| o.parent);
        let mut ops: Vec<Box<dyn Op>> = vec![];
        for k in self.proj.doc().children_of(id) {
            match self.proj.reparent_ops(k, up) {
                Ok(o) => ops.extend(o),
                Err(e) => return self.say(format!("Delete: {e}")),
            }
        }
        ops.push(Box::new(RemoveObject { id }));
        match self.tl.execute(&mut self.proj, "Delete", Box::new(Batch::new(ops)), Some(before)) {
            Ok(()) => {
                self.sel = None;
                self.follow_project(true);
                self.say(format!("Deleted {name}"));
            }
            Err(e) => self.say(format!("Delete: {e}")),
        }
    }

    /// Finishes a mesh tool: the working copy `ed.mesh` becomes ONE undo step in the project (nothing
    /// changed: no step). `before` is the app state from before the action when the action changed
    /// that too (loading the world, opening a scene); both then undo together.
    pub(crate) fn commit_edit(&mut self, label: &str, before: Option<Snap>) {
        if let Err(e) = self.tl.commit(&mut self.ed, &mut self.proj, label, before) {
            self.say(format!("{label}: {e}"));
        }
    }

    /// After undo / redo moved the project: leave edit mode when the edited object is gone.
    pub(crate) fn follow_project(&mut self, moved: bool) {
        if moved && !self.ed.exists(&self.proj) {
            self.edit = false;
            self.modal = None;
        }
    }

    pub(crate) fn undo_step(&mut self) {
        let (now, was) = (self.snapshot(), self.world());
        match self.tl.undo(&mut self.proj, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.apply_snap(s);
                }
                self.leave_world_view(was);
                self.follow_project(m.mesh);
                self.say("Undo");
            }
            None => self.say("Nothing to undo"),
        }
    }

    pub(crate) fn redo_step(&mut self) {
        let (now, was) = (self.snapshot(), self.world());
        match self.tl.redo(&mut self.proj, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.apply_snap(s);
                }
                self.leave_world_view(was);
                self.follow_project(m.mesh);
                self.say("Redo");
            }
            None => self.say("Nothing to redo"),
        }
    }

    pub(crate) fn reset_scene(&mut self) {
        self.ann.clear();
        self.meas.clear();
        self.tl.clear();
        (self.proj, self.ed, self.objs) = cube_project();
        self.sculpt = false;
        self.edit = false;
        self.modal = None;
        self.mesh_slot = SLOT_CUBE;
        self.sel = Some(SLOT_CUBE);
        self.cursor = [0.0; 3];
        self.view = View::new();
        self.frame = 1;
        self.playing = 0;
    }

    pub(crate) fn save_scene(&mut self) {
        self.saved = Some(Saved {
            snap: self.snapshot(),
            mesh: self.ed.mesh.clone(),
            select: self.ed.select.clone(),
            mode: self.ed.mode,
            world: self.world(),
            present: (0..self.nslots()).map(|i| self.exists(i)).collect(),
            xf: (0..self.nslots()).map(|i| self.base_xf(i)).collect(),
            anim: (0..self.nslots()).map(|i| self.proj.doc().animation(self.objs[i]).cloned()).collect(),
        });
        self.say("Saved");
    }

    /// Opening is one undo step (Ctrl Z returns to what you had), mesh included. A slot the saved scene
    /// has and the scene now lacks gets a new object; one the scene has and the saved one lacks is removed.
    pub(crate) fn open_scene(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                let (before, was) = (self.snapshot(), self.world());
                self.ed.checkpoint();
                // App state, objects, transforms, keyframes and the mesh are ONE undo step.
                self.tl.begin(&mut self.proj, "Open scene", before);
                for i in 0..self.nslots() {
                    let id = self.objs[i];
                    let mut added = None;
                    // The cube slot is the Test world or not, as saved.
                    let role = if s.world { ObjectRole::EndlessWorld } else { ObjectRole::Normal };
                    // Objects added after the save (slots the saved scene does not know) are removed again.
                    let ops: Vec<Box<dyn Op>> = match (self.exists(i), s.present.get(i).copied().unwrap_or(false)) {
                        (true, true) => {
                            let mut ops: Vec<Box<dyn Op>> = vec![
                                Box::new(SetTransform { id, transform: s.xf[i] }),
                                Box::new(SetAnimation { id, animation: s.anim[i].clone() }),
                            ];
                            if i == SLOT_CUBE {
                                ops.push(Box::new(SetRole { id, role }));
                            }
                            ops
                        }
                        (true, false) => vec![Box::new(RemoveObject { id })],
                        (false, true) => {
                            let (mut ops, new) = self.new_slot_ops(i, None);
                            ops.push(Box::new(SetTransform { id: new, transform: s.xf[i] }));
                            ops.push(Box::new(SetAnimation { id: new, animation: s.anim[i].clone() }));
                            if i == SLOT_CUBE {
                                ops.push(Box::new(SetRole { id: new, role }));
                            }
                            added = Some(new);
                            ops
                        }
                        (false, false) => vec![],
                    };
                    if ops.is_empty() {
                        continue;
                    }
                    match self.tl.live(&mut self.proj, Box::new(Batch::new(ops))) {
                        Ok(()) => {
                            if let Some(new) = added {
                                self.objs[i] = new;
                            }
                        }
                        Err(e) => self.say(format!("Open scene: {e}")),
                    }
                }
                // The saved selection; the slots are the objects just made current. The world role was
                // restored by the ops above, so only the view needs to follow.
                let mut snap = s.snap;
                snap.objs = self.objs.clone();
                self.apply_snap(snap);
                self.leave_world_view(was);
                self.edit = false;
                self.modal = None;
                // Without a cube there is no mesh to commit (the group still closes as one step).
                if self.exists(self.mesh_slot) {
                    self.ed.mesh = s.mesh;
                    self.ed.select = s.select;
                    self.ed.mode = s.mode;
                    if let Err(e) = self.tl.commit_joined(&mut self.ed, &mut self.proj, "Open scene") {
                        self.say(format!("Open scene: {e}"));
                    }
                }
                self.say("Opened saved scene");
            }
            None => self.say("Nothing saved yet"),
        }
    }
}
