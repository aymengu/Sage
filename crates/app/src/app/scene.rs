//! Scene state, the single undo timeline and save/load (the object state still goes through `Snap`
//! until it moves into the `Project`, README What next 0b).
//!
//! **Undo has one timeline** (`Blender.tl`, `forge_core::Timeline`): a step is app state (`Snap`),
//! a committed mesh edit in the `Project`, or both. Mesh tools change `ed.mesh` freely and call
//! `commit_edit` once when they finish; object-level changes call `push_undo` before they change.

use crate::prelude::*;

/// The built-in scene as a document of three objects (camera, cube, light, the order of the app's
/// fixed slots), and the edit session opened on the cube. Transforms still live in `Blender.pos`
/// until What next 0b-app step 3; `objs` only names the document objects for the later steps.
pub(crate) fn cube_project() -> (Project, EditSession, [ObjectId; 3]) {
    let cube = EditMesh { pos: CV0.to_vec(), faces: CF.iter().map(|f| f.to_vec()).collect(), creases: BTreeMap::new() };
    let mesh = cube.to_mesh(None).expect("the built-in cube is a valid mesh");
    let mut proj = Project::new();
    let cam = proj.add_default_camera().expect("an empty project accepts the camera");
    let cube_id = proj.add_mesh_object("Cube", mesh).expect("the camera does not block the cube");
    let light = proj.add_default_light().expect("the light is a plain object");
    proj.clear_history();
    let ed = EditSession::open(&proj, cube_id).expect("the cube is a mesh object");
    (proj, ed, [cam, cube_id, light])
}

impl Blender {
    // ── object transforms live in the document (What next 0b-app step 3) ──
    // Reads go through these three. The position is the POSE at the current frame (base transform
    // with the keyframes applied, `Document::pose_at`); rotation and scale are the cube's base.
    /// Position of slot `i` (0 camera, 1 cube, 2 light) at the current frame.
    pub(crate) fn obj_pos(&self, i: usize) -> V3 {
        self.proj.doc().pose_at(self.objs[i], self.frame).map_or([0.0; 3], |t| t.translation.to_array())
    }

    /// Euler rotation (radians) of the cube; the camera and the light have none yet.
    pub(crate) fn cube_rot(&self) -> V3 {
        self.proj.doc().object(self.objs[1]).map_or([0.0; 3], |o| o.transform.euler_xyz().to_array())
    }

    /// Scale of the cube; the camera and the light have none yet.
    pub(crate) fn cube_scl(&self) -> V3 {
        self.proj.doc().object(self.objs[1]).map_or([1.0; 3], |o| o.transform.scale.to_array())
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

    /// Is slot `i` hidden (the document's `visible` flag is off)?
    pub(crate) fn is_hidden(&self, i: usize) -> bool {
        !self.proj.doc().object(self.objs[i]).is_none_or(|o| o.visible)
    }

    /// Show / hide slots as ONE undo step; `want[i]` is `Some(visible)` for the slots to change.
    /// Slots that already are as wanted are skipped; no change, no step. Call it BEFORE changing the
    /// selection in the same action, so the step records the state from before.
    pub(crate) fn set_visible(&mut self, label: &str, want: [Option<bool>; 3]) {
        let ops: Vec<Box<dyn Op>> = (0..3)
            .filter_map(|i| {
                let v = want[i]?;
                (self.is_hidden(i) == v).then(|| Box::new(SetVisible { id: self.objs[i], visible: v }) as Box<dyn Op>)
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
        Snap { deleted: self.deleted, sel: self.sel, world: self.world }
    }

    pub(crate) fn apply_snap(&mut self, s: Snap) {
        // Leaving the Test world: its camera sits at walking height, which would be inside the restored object.
        if self.world && !s.world {
            if let Some(v) = self.wld.view_before.clone() {
                self.view = v;
            }
        }
        self.deleted = s.deleted;
        self.sel = s.sel;
        self.world = s.world;
    }

    /// An undo step for a change of app state (object move, delete, keyframe ...): call it BEFORE the change.
    pub(crate) fn push_undo(&mut self) {
        let s = self.snapshot();
        self.tl.push(&mut self.proj, s);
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
    fn follow_project(&mut self, moved: bool) {
        if moved && !self.ed.exists(&self.proj) {
            self.edit = false;
            self.modal = None;
        }
    }

    pub(crate) fn undo_step(&mut self) {
        let now = self.snapshot();
        match self.tl.undo(&mut self.proj, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.apply_snap(s);
                }
                self.follow_project(m.mesh);
                self.say("Undo");
            }
            None => self.say("Nothing to undo"),
        }
    }

    pub(crate) fn redo_step(&mut self) {
        let now = self.snapshot();
        match self.tl.redo(&mut self.proj, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.apply_snap(s);
                }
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
        self.world = false;
        self.sel = Some(1);
        self.deleted = [false; 3];
        self.cursor = [0.0; 3];
        self.view = View::new();
        self.frame = 1;
        self.playing = 0;
    }

    pub(crate) fn save_scene(&mut self) {
        self.saved = Some(Saved { snap: self.snapshot(), mesh: self.ed.mesh.clone(), select: self.ed.select.clone(), mode: self.ed.mode, xf: [0, 1, 2].map(|i| self.base_xf(i)), anim: [0, 1, 2].map(|i| self.proj.doc().animation(self.objs[i]).cloned()) });
        self.say("Saved");
    }

    /// Opening is one undo step (Ctrl Z returns to what you had), mesh included.
    pub(crate) fn open_scene(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                let before = self.snapshot();
                self.ed.checkpoint();
                // App state, object transforms, keyframes and the mesh are ONE undo step.
                self.tl.begin(&mut self.proj, "Open scene", before);
                for i in 0..3 {
                    let ops: [Box<dyn Op>; 2] = [
                        Box::new(SetTransform { id: self.objs[i], transform: s.xf[i] }),
                        Box::new(SetAnimation { id: self.objs[i], animation: s.anim[i].clone() }),
                    ];
                    for op in ops {
                        if let Err(e) = self.tl.live(&mut self.proj, op) {
                            self.say(format!("Open scene: {e}"));
                        }
                    }
                }
                self.apply_snap(s.snap);
                self.ed.mesh = s.mesh;
                self.ed.select = s.select;
                self.ed.mode = s.mode;
                self.edit = false;
                self.modal = None;
                if let Err(e) = self.tl.commit_joined(&mut self.ed, &mut self.proj, "Open scene") {
                    self.say(format!("Open scene: {e}"));
                }
                self.say("Opened saved scene");
            }
            None => self.say("Nothing saved yet"),
        }
    }
}
