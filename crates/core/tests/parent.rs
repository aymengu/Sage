//! `SetParent` (README step 6 groundwork): the outliner's hierarchy changes as undoable document ops.

use forge_core::geometry::Mesh;
use forge_core::ops::{Batch, RemoveObject, SetParent};
use forge_core::{ObjectId, OpError, Project};

fn three() -> (Project, ObjectId, ObjectId, ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    (p, a, b, c)
}

fn parent(p: &Project, id: ObjectId) -> Option<ObjectId> {
    p.doc().object(id).unwrap().parent
}

#[test]
fn reparent_is_one_undo_step_and_redo_restores_it() {
    let (mut p, a, b, _) = three();
    p.execute("Parent", SetParent { id: b, parent: Some(a) }).unwrap();
    assert_eq!(parent(&p, b), Some(a));
    assert_eq!(p.doc().children_of(a), vec![b]);
    assert!(p.undo());
    assert_eq!(parent(&p, b), None);
    assert!(p.redo());
    assert_eq!(parent(&p, b), Some(a));
}

#[test]
fn clearing_the_parent_undoes_back_to_the_old_one() {
    let (mut p, a, b, _) = three();
    p.execute("Parent", SetParent { id: b, parent: Some(a) }).unwrap();
    p.execute("Unparent", SetParent { id: b, parent: None }).unwrap();
    assert_eq!(parent(&p, b), None);
    assert!(p.undo());
    assert_eq!(parent(&p, b), Some(a));
}

#[test]
fn self_and_descendant_parents_are_refused_and_change_nothing() {
    let (mut p, a, b, c) = three();
    p.execute("p", SetParent { id: b, parent: Some(a) }).unwrap();
    p.execute("p", SetParent { id: c, parent: Some(b) }).unwrap();
    let before = p.doc().clone();
    let rev = p.revision();
    assert_eq!(p.execute("x", SetParent { id: a, parent: Some(a) }), Err(OpError::WouldCycle(a)));
    assert_eq!(p.execute("x", SetParent { id: a, parent: Some(c) }), Err(OpError::WouldCycle(a)));
    assert_eq!(p.doc(), &before);
    assert_eq!(p.revision(), rev);
}

#[test]
fn missing_object_or_parent_is_refused() {
    let (mut p, a, _, _) = three();
    let gone = ObjectId(9999);
    assert_eq!(p.execute("x", SetParent { id: gone, parent: Some(a) }), Err(OpError::MissingObject(gone)));
    assert_eq!(p.execute("x", SetParent { id: a, parent: Some(gone) }), Err(OpError::MissingObject(gone)));
}

#[test]
fn a_batch_that_ends_in_a_cycle_rolls_back_whole() {
    let (mut p, a, b, _) = three();
    let before = p.doc().clone();
    let batch = Batch::new(vec![
        Box::new(SetParent { id: b, parent: Some(a) }),
        Box::new(SetParent { id: a, parent: Some(b) }),
    ]);
    assert!(p.execute("swap", batch).is_err());
    assert_eq!(p.doc(), &before);
}

#[test]
fn a_parent_with_children_cannot_be_removed_but_unparenting_first_works() {
    let (mut p, a, b, _) = three();
    p.execute("p", SetParent { id: b, parent: Some(a) }).unwrap();
    assert_eq!(p.execute("rm", RemoveObject { id: a }), Err(OpError::HasChildren(a)));
    let batch = Batch::new(vec![Box::new(SetParent { id: b, parent: None }), Box::new(RemoveObject { id: a })]);
    p.execute("rm", batch).unwrap();
    assert!(p.doc().object(a).is_none());
    assert!(p.undo());
    assert_eq!(parent(&p, b), Some(a));
}
