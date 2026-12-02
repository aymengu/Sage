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
    // ── object transform reads: ONE seam (What next 0b-app step 2) ──
    // Every read of an object's transform goes through these. Today they read the prototype fields;
    // step 3 changes only their bodies to read the document (`Project` + the evaluated pose).
    /// Position of slot `i` (0 camera, 1 cube, 2 light).
    pub(crate) fn obj_pos(&self, i: usize) -> V3 {
        self.pos[i]
    }

    /// Euler rotation (radians) of the cube; the camera and the light have none yet.
    pub(crate) fn cube_rot(&self) -> V3 {
        self.rot
    }

    /// Scale of the cube; the camera and the light have none yet.
    pub(crate) fn cube_scl(&self) -> V3 {
        self.scl
    }

    pub(crate) fn set_frame(&mut self, f: i32) {
        self.frame = f.clamp(1, 250);
    }

    // ── undo / redo / scene ──
    pub(crate) fn snapshot(&self) -> Snap {
        Snap { pos: self.pos, rot: self.rot, scl: self.scl, hidden: self.hidden, deleted: self.deleted, sel: self.sel, kf: self.kf.clone(), world: self.world }
    }

    pub(crate) fn apply_snap(&mut self, s: Snap) {
        // Leaving the Test world: its camera sits at walking height, which would be inside the restored object.
        if self.world && !s.world {
            if let Some(v) = self.wld.view_before.clone() {
                self.view = v;
            }
        }
        self.pos = s.pos;
        self.rot = s.rot;
        self.scl = s.scl;
        self.hidden = s.hidden;
        self.deleted = s.deleted;
        self.sel = s.sel;
        self.kf = s.kf;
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
        self.kf = [BTreeMap::new(), BTreeMap::new(), BTreeMap::new()];
        self.kf_frame = 0;
        self.sel = Some(1);
        self.hidden = [false; 3];
        self.deleted = [false; 3];
        self.pos = [CAMP, [0.0; 3], LITP];
        self.rot = [0.0; 3];
        self.scl = [1.0; 3];
        self.cursor = [0.0; 3];
        self.view = View::new();
        self.frame = 1;
        self.playing = 0;
    }

    pub(crate) fn save_scene(&mut self) {
        self.saved = Some(Saved { snap: self.snapshot(), mesh: self.ed.mesh.clone(), select: self.ed.select.clone(), mode: self.ed.mode });
        self.say("Saved");
    }

    /// Opening is one undo step (Ctrl Z returns to what you had), mesh included.
    pub(crate) fn open_scene(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                let before = self.snapshot();
                self.ed.checkpoint();
                self.apply_snap(s.snap);
                self.ed.mesh = s.mesh;
                self.ed.select = s.select;
                self.ed.mode = s.mode;
                self.edit = false;
                self.modal = None;
                self.kf_frame = 0;
                self.commit_edit("Open scene", Some(before));
                self.say("Opened saved scene");
            }
            None => self.say("Nothing saved yet"),
        }
    }
}
