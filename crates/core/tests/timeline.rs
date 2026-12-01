//! The single undo timeline: app state and document mesh edits undo in the order they happened.

use forge_core::geometry::{Mesh, SelectMode, Selection};
use forge_core::{EditSession, OpError, Project, Timeline};

/// Stands in for the app's `Snap` (object transforms, world flag ...).
#[derive(Clone, Debug, PartialEq)]
struct App {
    x: i32,
    world: bool,
}

struct Sim {
    p: Project,
    ed: EditSession,
    tl: Timeline<App>,
    app: App,
}

impl Sim {
    fn new(limit: usize) -> Self {
        let mut p = Project::new();
        let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
        p.clear_history();
        let ed = EditSession::open(&p, id).unwrap();
        Self { p, ed, tl: Timeline::new(limit), app: App { x: 0, world: false } }
    }

    /// An object move: app state only, snapshot taken before.
    fn mv(&mut self) {
        self.tl.push(self.app.clone());
        self.app.x += 1;
    }

    /// A mesh edit tool: checkpoint, change the working copy, commit.
    fn edit(&mut self, z: f32) {
        self.ed.checkpoint();
        self.ed.mesh.pos[0][2] = z;
        self.tl.commit(&mut self.ed, &mut self.p, "Edit", None).unwrap();
    }

    fn undo(&mut self) -> bool {
        let now = self.app.clone();
        match self.tl.undo(&mut self.p, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.app = s;
                }
                true
            }
            None => false,
        }
    }

    fn redo(&mut self) -> bool {
        let now = self.app.clone();
        match self.tl.redo(&mut self.p, &mut self.ed, move || now) {
            Some(m) => {
                if let Some(s) = m.restore {
                    self.app = s;
                }
                true
            }
            None => false,
        }
    }

    /// (object x, z of vertex 0 in the working copy, in the document).
    fn state(&self) -> (i32, f32, f32) {
        let doc = self.p.doc().mesh(self.p.mesh_id_of(self.ed.object().unwrap()).unwrap()).unwrap().positions()[0].z;
        (self.app.x, self.ed.mesh.pos[0][2], doc)
    }
}

#[test]
fn moves_and_edits_undo_and_redo_in_the_order_they_happened() {
    let mut s = Sim::new(64);
    let z0 = s.state().1;
    let mut seen = vec![s.state()];
    s.mv();
    seen.push(s.state());
    s.edit(5.0);
    seen.push(s.state());
    s.mv();
    seen.push(s.state());
    s.edit(6.0);
    seen.push(s.state());
    assert_eq!(seen[4], (2, 6.0, 6.0));

    // Move the object, extrude, undo twice: the case two separate stacks get wrong.
    for want in seen.iter().rev().skip(1) {
        assert!(s.undo());
        assert_eq!(s.state(), *want);
    }
    assert!(!s.undo(), "nothing left");
    assert_eq!(s.state(), (0, z0, z0));
    for want in seen.iter().skip(1) {
        assert!(s.redo());
        assert_eq!(s.state(), *want);
    }
    assert!(!s.redo());
}

#[test]
fn an_action_that_changes_both_is_one_step() {
    let mut s = Sim::new(64);
    let before = s.app.clone();
    // Like loading the test world: app flag and mesh change together.
    s.ed.checkpoint();
    s.ed.mesh.pos[0][2] = 9.0;
    s.app.world = true;
    assert!(s.tl.commit(&mut s.ed, &mut s.p, "World", Some(before)).unwrap());
    assert_eq!(s.tl.len(), 1);
    assert!(s.undo());
    assert!(!s.app.world);
    assert_ne!(s.state().2, 9.0);
    assert!(s.redo());
    assert!(s.app.world);
    assert_eq!(s.state().2, 9.0);
}

#[test]
fn an_app_state_change_with_an_unchanged_mesh_is_still_a_step_but_has_no_document_step() {
    let mut s = Sim::new(64);
    let before = s.app.clone();
    s.ed.checkpoint();
    s.app.world = true;
    assert!(!s.tl.commit(&mut s.ed, &mut s.p, "Open", Some(before)).unwrap());
    assert_eq!(s.tl.len(), 1);
    let rev = s.p.revision();
    assert!(s.undo());
    assert_eq!(s.p.revision(), rev, "the document was not touched");
    assert!(!s.app.world);
}

#[test]
fn an_unchanged_edit_makes_no_step() {
    let mut s = Sim::new(64);
    s.ed.checkpoint();
    assert!(!s.tl.commit(&mut s.ed, &mut s.p, "Nothing", None).unwrap());
    assert!(s.tl.is_empty());
}

#[test]
fn cancel_last_drops_an_announced_step() {
    let mut s = Sim::new(64);
    s.mv(); // a modal object move announces itself ...
    s.tl.cancel_last(); // ... and Esc takes the announcement back
    s.app.x = 0;
    assert!(s.tl.is_empty() && !s.tl.can_redo());
}

#[test]
fn a_new_action_after_undo_clears_redo_and_an_old_document_redo_never_comes_back() {
    let mut s = Sim::new(64);
    s.edit(1.0); // A
    s.edit(2.0); // B
    assert!(s.undo()); // B undone
    assert!(s.undo()); // A undone
    assert!(s.redo()); // A back
    s.mv(); // a new action: B can no longer be redone
    assert!(!s.tl.can_redo());
    s.edit(3.0); // C
    assert!(s.undo());
    assert!(s.redo());
    assert_eq!(s.state(), (1, 3.0, 3.0), "redo brings back C, not the forgotten B");
    assert!(s.undo() && s.undo() && s.undo());
    assert_eq!(s.state().0, 0);
    assert!(!s.undo());
}

#[test]
fn the_limit_drops_the_oldest_steps_and_what_is_left_stays_aligned() {
    let mut s = Sim::new(3);
    s.edit(1.0);
    s.edit(2.0);
    s.edit(3.0);
    s.edit(4.0); // the oldest step (the first edit) falls off the timeline
    assert_eq!(s.tl.len(), 3);
    assert!(s.undo() && s.undo() && s.undo());
    assert!(!s.undo(), "the timeline ends where its oldest kept step ends");
    assert_eq!(s.state(), (0, 1.0, 1.0), "the dropped step stays applied");
    assert!(s.p.can_undo(), "the project still remembers it, but nothing reaches it");
    assert!(s.redo() && s.redo() && s.redo());
    assert_eq!(s.state(), (0, 4.0, 4.0));
}

#[test]
fn undo_and_redo_bring_back_the_selection_of_the_edit() {
    let mut s = Sim::new(64);
    s.ed.mode = SelectMode::Face;
    let top = s.ed.mesh.faces.iter().position(|f| f.iter().all(|v| s.ed.mesh.pos[*v][2] > 0.0)).unwrap();
    s.ed.select = Selection::none(8).toggle_face(&s.ed.mesh, top);
    let picked = s.ed.select.clone();

    s.ed.checkpoint();
    let sel = s.ed.select.clone();
    let new = s.ed.mesh.extrude(&sel).unwrap();
    for v in &new {
        s.ed.mesh.pos[*v][2] += 1.0;
    }
    s.ed.select = Selection::from_faces(&s.ed.mesh, &[top].into_iter().collect());
    let after = s.ed.select.clone();
    s.tl.commit(&mut s.ed, &mut s.p, "Extrude", None).unwrap();
    assert_eq!(s.ed.mesh.pos.len(), 12);

    assert!(s.undo());
    assert_eq!((s.ed.mesh.pos.len(), s.ed.mode), (8, SelectMode::Face));
    assert_eq!(s.ed.select, picked);
    assert!(s.redo());
    assert_eq!(s.ed.mesh.pos.len(), 12);
    assert_eq!(s.ed.select, after);
}

#[test]
fn a_refused_commit_throws_the_work_away_and_still_records_the_app_step() {
    let mut s = Sim::new(64);
    s.ed.checkpoint();
    s.ed.mesh.faces[0][0] = 999; // not a vertex of this mesh
    let r = s.tl.commit(&mut s.ed, &mut s.p, "Bad", None);
    assert!(matches!(r, Err(OpError::InvalidMesh(_))));
    assert!(s.tl.is_empty());
    assert!(!s.ed.is_dirty(&s.p), "the broken working copy is gone");

    let before = s.app.clone();
    s.ed.checkpoint();
    s.ed.mesh.faces[0][0] = 999;
    s.app.world = true;
    assert!(s.tl.commit(&mut s.ed, &mut s.p, "Bad", Some(before)).is_err());
    assert_eq!(s.tl.len(), 1, "the app state change is still undoable");
    assert!(s.undo());
    assert!(!s.app.world);
}

// ───────────── object ops (README What next 0b): the document is the state, no `Snap` ─────────────

mod object_ops {
    use forge_core::geometry::glam::Vec3;
    use forge_core::geometry::Mesh;
    use forge_core::ops::{Batch, RemoveObject, SetTransform, SetVisible};
    use forge_core::{EditSession, ObjectId, OpError, Project, Timeline, Transform};

    struct Rig {
        p: Project,
        ed: EditSession,
        tl: Timeline<bool>,
        cube: ObjectId,
        other: ObjectId,
    }

    fn rig() -> Rig {
        let mut p = Project::new();
        let other = p.add_mesh_object("Other", Mesh::cube(1.0)).unwrap();
        let cube = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
        p.clear_history();
        let ed = EditSession::open(&p, cube).unwrap();
        Rig { p, ed, tl: Timeline::new(64), cube, other }
    }

    impl Rig {
        fn at(&self, id: ObjectId) -> Vec3 {
            self.p.doc().object(id).unwrap().transform.translation
        }
        fn go(&mut self, id: ObjectId, x: f32) {
            let t = Transform::from_translation(Vec3::new(x, 0.0, 0.0));
            self.tl.execute(&mut self.p, "Move", Box::new(SetTransform { id, transform: t }), None).unwrap();
        }
        fn edit(&mut self, z: f32) {
            self.ed.checkpoint();
            self.ed.mesh.pos[0][2] = z;
            self.tl.commit(&mut self.ed, &mut self.p, "Edit", None).unwrap();
        }
        fn undo(&mut self) -> bool {
            self.tl.undo(&mut self.p, &mut self.ed, || false).is_some()
        }
        fn redo(&mut self) -> bool {
            self.tl.redo(&mut self.p, &mut self.ed, || false).is_some()
        }
    }

    #[test]
    fn object_moves_and_mesh_edits_share_one_timeline() {
        let mut r = rig();
        r.go(r.cube, 1.0);
        r.edit(5.0);
        r.go(r.other, 2.0);
        assert_eq!(r.tl.len(), 3);
        // Undo in the order they happened: the move of the other object, the edit, the first move.
        assert!(r.undo());
        assert_eq!(r.at(r.other), Vec3::ZERO);
        assert_eq!(r.ed.mesh.pos[0][2], 5.0, "the edit is still there");
        assert!(r.undo());
        assert_ne!(r.ed.mesh.pos[0][2], 5.0, "the edit is undone, the working copy followed");
        assert_eq!(r.at(r.cube).x, 1.0);
        assert!(r.undo());
        assert_eq!(r.at(r.cube), Vec3::ZERO);
        assert!(!r.undo());
        for _ in 0..3 {
            assert!(r.redo());
        }
        assert_eq!((r.at(r.cube).x, r.at(r.other).x, r.ed.mesh.pos[0][2]), (1.0, 2.0, 5.0));
    }

    #[test]
    fn a_batch_of_object_ops_is_one_step() {
        let mut r = rig();
        let t = Transform::from_translation(Vec3::new(0.0, 3.0, 0.0));
        let ops: Vec<Box<dyn forge_core::Op>> = vec![
            Box::new(SetTransform { id: r.cube, transform: t }),
            Box::new(SetTransform { id: r.other, transform: t }),
            Box::new(SetVisible { id: r.other, visible: false }),
        ];
        r.tl.execute(&mut r.p, "Move both", Box::new(Batch::new(ops)), None).unwrap();
        assert_eq!(r.tl.len(), 1);
        assert!(r.undo());
        assert_eq!((r.at(r.cube), r.at(r.other)), (Vec3::ZERO, Vec3::ZERO));
        assert!(r.p.doc().object(r.other).unwrap().visible);
        assert!(r.redo());
        assert_eq!(r.at(r.cube).y, 3.0);
        assert!(!r.p.doc().object(r.other).unwrap().visible);
    }

    #[test]
    fn deleting_the_edited_object_is_undoable_and_the_session_follows() {
        let mut r = rig();
        r.p.execute("Select", forge_core::ops::SetSelection { ids: vec![r.cube] }).unwrap();
        r.p.clear_history();
        r.tl.execute(&mut r.p, "Delete", Box::new(RemoveObject { id: r.cube }), None).unwrap();
        assert!(!r.ed.exists(&r.p), "the edited object is gone: the app leaves edit mode");
        assert!(r.undo());
        assert!(r.ed.exists(&r.p), "undo brings it back under the same id");
        assert_eq!(r.p.doc().selection(), &[r.cube], "and the selection with it");
        assert!(r.redo());
        assert!(r.p.doc().object(r.cube).is_none());
    }

    #[test]
    fn a_refused_op_records_nothing() {
        let mut r = rig();
        let (rev, len) = (r.p.revision(), r.tl.len());
        let ghost = ObjectId(9999);
        let e = r.tl.execute(&mut r.p, "Move", Box::new(SetTransform { id: ghost, transform: Transform::IDENTITY }), Some(true));
        assert_eq!(e, Err(OpError::MissingObject(ghost)));
        assert_eq!((r.p.revision(), r.tl.len()), (rev, len), "no step, not even for the app state that came with it");
        // A batch that fails half way rolls the first op back.
        let t = Transform::from_translation(Vec3::X);
        let ops: Vec<Box<dyn forge_core::Op>> = vec![
            Box::new(SetTransform { id: r.cube, transform: t }),
            Box::new(SetTransform { id: ghost, transform: t }),
        ];
        assert!(r.tl.execute(&mut r.p, "Move", Box::new(Batch::new(ops)), None).is_err());
        assert_eq!(r.at(r.cube), Vec3::ZERO);
        assert_eq!(r.tl.len(), len);
    }

    #[test]
    fn app_state_that_came_with_the_op_undoes_with_it() {
        let mut r = rig();
        r.tl
            .execute(&mut r.p, "Move", Box::new(SetTransform { id: r.cube, transform: Transform::from_translation(Vec3::Y) }), Some(false))
            .unwrap();
        let m = r.tl.undo(&mut r.p, &mut r.ed, || true).unwrap();
        assert_eq!(m.restore, Some(false), "the app state from before comes back");
        assert!(m.mesh, "and the document step was undone");
        assert_eq!(r.at(r.cube), Vec3::ZERO);
    }
}
