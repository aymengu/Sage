//! Scene snapshots, undo/redo and save/load (to be replaced by `forge_core::Project`).

use crate::prelude::*;

impl Blender {
    pub(crate) fn set_frame(&mut self, f: i32) {
        self.frame = f.clamp(1, 250);
    }

    // ── undo / redo / scene ──
    pub(crate) fn snapshot(&self) -> Snap {
        Snap { pos: self.pos, rot: self.rot, scl: self.scl, hidden: self.hidden, deleted: self.deleted, sel: self.sel, cv: self.ed.mesh.pos.clone(), cf: self.ed.mesh.faces.clone(), cc: self.ed.mesh.creases.clone(), kf: self.kf.clone(), world: self.world, pick: self.ed.select.clone(), sel_mode: self.ed.mode }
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
        // The picked selection comes back with the mesh it was made on; one of another size is stale.
        self.ed.select = if s.pick.verts.len() == s.cv.len() { s.pick } else { Selection::none(s.cv.len()) };
        self.ed.mode = s.sel_mode;
        self.ed.mesh.pos = s.cv;
        self.ed.mesh.faces = s.cf;
        self.ed.mesh.creases = s.cc;
        self.kf = s.kf;
        self.world = s.world;
    }

    pub(crate) fn push_undo(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub(crate) fn undo_step(&mut self) {
        match self.undo.pop() {
            Some(s) => {
                let cur = self.snapshot();
                self.redo.push(cur);
                self.apply_snap(s);
                self.say("Undo");
            }
            None => self.say("Nothing to undo"),
        }
    }

    pub(crate) fn redo_step(&mut self) {
        match self.redo.pop() {
            Some(s) => {
                let cur = self.snapshot();
                self.undo.push(cur);
                self.apply_snap(s);
                self.say("Redo");
            }
            None => self.say("Nothing to redo"),
        }
    }

    pub(crate) fn reset_scene(&mut self) {
        self.ann.clear();
        self.meas.clear();
        self.undo.clear();
        self.redo.clear();
        self.sculpt = false;
        self.edit = false;
        self.ed.select = Selection::none(CV0.len());
        self.ed.mode = SelectMode::Vertex;
        self.modal = None;
        self.ed.mesh.pos = CV0.to_vec();
        self.ed.mesh.faces = CF.iter().map(|f| f.to_vec()).collect();
        self.ed.mesh.creases.clear();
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
        self.saved = Some(self.snapshot());
        self.say("Saved");
    }

    pub(crate) fn open_scene(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                self.apply_snap(s);
                self.edit = false;
                self.modal = None;
                self.kf_frame = 0;
                self.say("Opened saved scene");
            }
            None => self.say("Nothing saved yet"),
        }
    }
}
