//! `ObjectRole` / `SetRole` (README What next 0b-app step 5): the app's "Test world" flag lives in the
//! document, on the object, so it undoes with the mesh it belongs to instead of in app state.

use forge_core::geometry::Mesh;
use forge_core::ops::{Batch, RemoveObject, SetRole};
use forge_core::{Document, EditSession, ObjectId, ObjectRole, Project, Timeline};

fn role(p: &Project, id: ObjectId) -> ObjectRole {
    p.doc().object(id).unwrap().role
}

#[test]
fn objects_start_normal() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    assert_eq!(role(&p, id), ObjectRole::Normal);
}

#[test]
fn set_role_is_one_undo_step_and_redo_restores_it() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("World", SetRole { id, role: ObjectRole::EndlessWorld }).unwrap();
    assert_eq!(role(&p, id), ObjectRole::EndlessWorld);
    assert!(p.undo());
    assert_eq!(role(&p, id), ObjectRole::Normal);
    assert!(p.redo());
    assert_eq!(role(&p, id), ObjectRole::EndlessWorld);
}

#[test]
fn set_role_on_a_missing_object_is_refused_and_changes_nothing() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Delete", RemoveObject { id }).unwrap();
    let revision = p.revision();
    assert!(p.execute("World", SetRole { id, role: ObjectRole::EndlessWorld }).is_err());
    assert_eq!(p.revision(), revision, "a refused op leaves the revision alone");
}

#[test]
fn a_batch_with_a_bad_role_op_is_all_or_nothing() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Delete", RemoveObject { id }).unwrap();
    let other = p.add_mesh_object("Other", Mesh::cube(1.0)).unwrap();
    let batch = Batch::new(vec![
        Box::new(SetRole { id: other, role: ObjectRole::EndlessWorld }),
        Box::new(SetRole { id, role: ObjectRole::EndlessWorld }), // missing: refuses the batch
    ]);
    assert!(p.execute("Both", batch).is_err());
    assert_eq!(role(&p, other), ObjectRole::Normal, "the first op was rolled back");
}

/// The point of the change: the role and the mesh the world loads are ONE step on the timeline, so
/// undo returns the cube AND clears the role, with no app-side flag to keep in sync.
#[test]
fn role_and_mesh_undo_together_in_one_timeline_step() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    let mut ed = EditSession::open(&p, id).unwrap();
    let mut tl: Timeline<()> = Timeline::new(64);

    ed.checkpoint();
    tl.begin(&mut p, "Test world", ());
    tl.live(&mut p, Box::new(SetRole { id, role: ObjectRole::EndlessWorld })).unwrap();
    ed.mesh.pos[0][2] += 5.0;
    tl.commit_joined(&mut ed, &mut p, "Test world").unwrap();
    assert_eq!(role(&p, id), ObjectRole::EndlessWorld);

    tl.undo(&mut p, &mut ed, || ()).unwrap();
    assert_eq!(role(&p, id), ObjectRole::Normal);
    assert!(!p.can_undo(), "exactly one step was undone");
    tl.redo(&mut p, &mut ed, || ()).unwrap();
    assert_eq!(role(&p, id), ObjectRole::EndlessWorld);
}

#[test]
fn the_role_survives_json_and_old_files_without_one_load_as_normal() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("World", SetRole { id, role: ObjectRole::EndlessWorld }).unwrap();

    let json = p.doc().to_json().unwrap();
    let back = Document::from_json(&json).unwrap();
    assert_eq!(back.object(id).unwrap().role, ObjectRole::EndlessWorld);

    // A file from before roles existed has no `role` key anywhere.
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                m.remove("role");
                m.values_mut().for_each(strip);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    assert!(!value.to_string().contains("\"role\""));
    let old = Document::from_json(&value.to_string()).unwrap();
    assert_eq!(old.object(id).unwrap().role, ObjectRole::Normal);
}
