//! Many objects at once: `SetTransforms` / `Project::set_transforms_live` (a G drag over K objects), removing K
//! copies (undo of a big Shift+D) and the child index behind `Document::has_children`.

use forge_core::document::Transform;
use forge_core::geometry::glam::Vec3;
use forge_core::geometry::Mesh;
use forge_core::ops::{Batch, OpError, RemoveObject, SetName, SetParent, SetTransforms};
use forge_core::{Document, ObjectId, Project};

fn scene(k: usize) -> (Project, Vec<ObjectId>) {
    let mut p = Project::new();
    let ids = (0..k).map(|_| p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap()).collect();
    (p, ids)
}

fn at(x: f32) -> Transform {
    Transform::from_translation(Vec3::new(x, 0.0, 0.0))
}

fn xs(p: &Project, ids: &[ObjectId]) -> Vec<f32> {
    ids.iter().map(|i| p.doc().object(*i).unwrap().transform.translation.x).collect()
}

#[test]
fn set_transforms_is_all_or_nothing_and_its_inverse_restores() {
    let (mut p, ids) = scene(3);
    let gone = ObjectId(9999);
    let err = p.execute("Move", SetTransforms { items: vec![(ids[0], at(1.0)), (gone, at(2.0)), (ids[1], at(3.0))] }).unwrap_err();
    assert_eq!(err, OpError::MissingObject(gone));
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0, 0.0], "a missing object leaves everything as it was");
    p.execute("Move", SetTransforms { items: vec![(ids[0], at(1.0)), (ids[2], at(3.0))] }).unwrap();
    assert_eq!(xs(&p, &ids), vec![1.0, 0.0, 3.0]);
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0, 0.0]);
    assert!(p.redo());
    assert_eq!(xs(&p, &ids), vec![1.0, 0.0, 3.0]);
}

#[test]
fn a_drag_of_many_events_is_one_undo_step_that_goes_back_to_the_start() {
    let (mut p, ids) = scene(50);
    let start = xs(&p, &ids);
    let steps_before = p.can_undo();
    p.begin_group("Move");
    for ev in 1..=40 {
        p.set_transforms_live(ids.iter().map(|i| (*i, at(ev as f32))).collect()).unwrap();
    }
    p.end_group();
    assert!(steps_before);
    assert_eq!(xs(&p, &ids), vec![40.0; 50]);
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), start, "one undo returns every object to where it was BEFORE the first event");
    assert!(p.redo());
    assert_eq!(xs(&p, &ids), vec![40.0; 50]);
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), start);
}

#[test]
fn a_drag_group_keeps_one_inverse_per_object_not_one_per_event() {
    let (mut p, ids) = scene(10);
    let rev = p.revision();
    p.begin_group("Move");
    for ev in 1..=100 {
        p.set_transforms_live(ids.iter().map(|i| (*i, at(ev as f32))).collect()).unwrap();
    }
    assert_eq!(p.revision(), rev + 100, "every event still counts as a document change (caches key on it)");
    p.end_group();
    // The step's inverse is applied in one go: undo must work, and a second drag after it starts from the same place.
    assert!(p.undo());
    p.begin_group("Move");
    p.set_transforms_live(vec![(ids[0], at(7.0))]).unwrap();
    p.end_group();
    assert_eq!(p.doc().object(ids[0]).unwrap().transform.translation.x, 7.0);
    assert!(p.undo());
    assert_eq!(p.doc().object(ids[0]).unwrap().transform.translation.x, 0.0);
}

#[test]
fn objects_that_join_the_drag_later_go_back_to_their_own_start() {
    let (mut p, ids) = scene(3);
    p.begin_group("Move");
    p.set_transforms_live(vec![(ids[0], at(1.0))]).unwrap();
    p.set_transforms_live(vec![(ids[0], at(2.0)), (ids[1], at(5.0))]).unwrap();
    p.set_transforms_live(vec![(ids[0], at(3.0)), (ids[1], at(6.0)), (ids[2], at(9.0))]).unwrap();
    p.end_group();
    assert_eq!(xs(&p, &ids), vec![3.0, 6.0, 9.0]);
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0, 0.0]);
}

#[test]
fn another_op_inside_the_group_keeps_its_place_in_the_undo_order() {
    let (mut p, ids) = scene(2);
    p.begin_group("Mixed");
    p.set_transforms_live(vec![(ids[0], at(1.0))]).unwrap();
    p.execute("Rename", SetName { id: ids[0], name: "Renamed".into() }).unwrap();
    p.set_transforms_live(vec![(ids[0], at(2.0)), (ids[1], at(4.0))]).unwrap();
    p.end_group();
    assert_eq!(p.doc().object(ids[0]).unwrap().name, "Renamed");
    assert_eq!(xs(&p, &ids), vec![2.0, 4.0]);
    assert!(p.undo());
    assert_eq!(p.doc().object(ids[0]).unwrap().name, "Cube");
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0]);
    assert!(p.redo());
    assert_eq!(p.doc().object(ids[0]).unwrap().name, "Renamed");
    assert_eq!(xs(&p, &ids), vec![2.0, 4.0]);
}

#[test]
fn cancelling_the_group_puts_every_object_back() {
    let (mut p, ids) = scene(20);
    let depth_before = p.can_undo();
    p.begin_group("Move");
    for ev in 1..=10 {
        p.set_transforms_live(ids.iter().map(|i| (*i, at(ev as f32))).collect()).unwrap();
    }
    p.cancel_group();
    assert_eq!(xs(&p, &ids), vec![0.0; 20]);
    assert_eq!(p.can_undo(), depth_before, "no step was added");
}

#[test]
fn a_missing_object_in_a_live_batch_changes_nothing_and_the_group_stays_usable() {
    let (mut p, ids) = scene(2);
    p.begin_group("Move");
    p.set_transforms_live(vec![(ids[0], at(1.0))]).unwrap();
    assert!(p.set_transforms_live(vec![(ids[1], at(5.0)), (ObjectId(777), at(5.0))]).is_err());
    assert_eq!(xs(&p, &ids), vec![1.0, 0.0], "the failed batch moved nothing, not even the object before the bad one");
    p.end_group();
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0]);
}

#[test]
fn live_transforms_outside_a_group_are_one_step_of_their_own() {
    let (mut p, ids) = scene(2);
    p.set_transforms_live(vec![(ids[0], at(2.0)), (ids[1], at(3.0))]).unwrap();
    assert_eq!(xs(&p, &ids), vec![2.0, 3.0]);
    assert!(p.undo());
    assert_eq!(xs(&p, &ids), vec![0.0, 0.0]);
}

#[test]
fn undoing_a_big_duplicate_of_a_big_selection_brings_back_the_selection_and_the_scene() {
    let (mut p, ids) = scene(3000);
    p.execute("Select", forge_core::ops::SetSelection { ids: ids.clone() }).unwrap();
    let snapshot = |p: &Project| -> (Vec<(ObjectId, String, Transform)>, Vec<ObjectId>) {
        (p.doc().objects().map(|(i, o)| (i, o.name.clone(), o.transform)).collect(), p.doc().selection().to_vec())
    };
    let before = snapshot(&p);
    let copies = p.duplicate_selected().unwrap();
    assert_eq!(copies.len(), 3000);
    assert_eq!(p.doc().selection(), copies.as_slice());
    assert!(p.undo());
    // (Not whole-document equality: ids are never reused, so `next_id` has moved on.)
    assert!(snapshot(&p) == before, "undo removes every copy and puts the old selection back");
    assert!(p.redo());
    assert_eq!(p.doc().selection(), copies.as_slice());
}

#[test]
fn removing_an_unselected_object_leaves_the_selection_alone_and_undo_restores_it() {
    let (mut p, ids) = scene(3);
    p.execute("Select", forge_core::ops::SetSelection { ids: vec![ids[2]] }).unwrap();
    p.execute("Remove", RemoveObject { id: ids[0] }).unwrap();
    assert_eq!(p.doc().selection(), &[ids[2]]);
    assert!(p.undo());
    assert!(p.doc().object(ids[0]).is_some());
    assert_eq!(p.doc().selection(), &[ids[2]]);
    p.execute("Remove", RemoveObject { id: ids[2] }).unwrap();
    assert!(p.doc().selection().is_empty());
    assert!(p.undo());
    assert_eq!(p.doc().selection(), &[ids[2]]);
}

#[test]
fn has_children_follows_parenting_removal_undo_and_a_saved_file() {
    let (mut p, ids) = scene(3);
    let (a, b, c) = (ids[0], ids[1], ids[2]);
    assert!(!p.doc().has_children(a));
    p.execute("Parent", SetParent { id: b, parent: Some(a) }).unwrap();
    assert!(p.doc().has_children(a));
    assert_eq!(p.doc().has_children(a), !p.doc().children_of(a).is_empty());
    assert_eq!(p.execute("Remove", RemoveObject { id: a }).unwrap_err(), OpError::HasChildren(a));
    p.execute("Parent", SetParent { id: c, parent: Some(a) }).unwrap();
    p.execute("Unparent", SetParent { id: b, parent: None }).unwrap();
    assert!(p.doc().has_children(a), "c is still under a");
    assert!(p.undo());
    assert!(p.undo());
    assert!(p.doc().has_children(a), "undoing both leaves b under a");
    // A document read from JSON has no saved index: it must be rebuilt.
    let json = p.doc().to_json().unwrap();
    let loaded = Document::load_json(&json).unwrap();
    assert!(loaded.has_children(a));
    assert!(!loaded.has_children(b));
    assert!(loaded == *p.doc(), "the index never takes part in equality");
    // Removing the child frees the parent again, in one op and through undo.
    p.execute("Batch", Batch::new(vec![Box::new(RemoveObject { id: b })])).unwrap();
    assert!(!p.doc().has_children(a));
    assert!(p.undo());
    assert!(p.doc().has_children(a));
}
