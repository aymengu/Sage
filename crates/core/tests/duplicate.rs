//! `Project::duplicate_object` and `Document::unique_name` (README step 6 groundwork: the app needs
//! more than one mesh object, and Shift+D is how a second one appears). Also pins that evaluation
//! shares meshes instead of copying them, which the GPU path will rely on.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::{RemoveObject, SetKey, SetName, SetTransform, SetVisible};
use forge_core::{Document, ObjectKind, Project, evaluate_scene};
use std::sync::Arc;

fn mesh_of(p: &Project, id: forge_core::ObjectId) -> Arc<Mesh> {
    let m = p.mesh_id_of(id).unwrap();
    p.doc().mesh(m).unwrap().clone()
}

#[test]
fn a_copy_has_its_own_ids_a_unique_name_and_the_same_look() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id: a, transform: Transform::from_translation(Vec3::new(2.0, 0.0, 0.0)) }).unwrap();
    p.execute("Hide", SetVisible { id: a, visible: false }).unwrap();

    let b = p.duplicate_object(a).unwrap();
    assert_ne!(a, b);
    assert_ne!(p.mesh_id_of(a).unwrap(), p.mesh_id_of(b).unwrap(), "each object owns a mesh id");
    assert!(Arc::ptr_eq(&mesh_of(&p, a), &mesh_of(&p, b)), "but the data is shared until an edit");
    let (oa, ob) = (p.doc().object(a).unwrap(), p.doc().object(b).unwrap());
    assert_eq!(ob.name, "Cube.001");
    assert_eq!(ob.transform, oa.transform);
    assert_eq!(ob.visible, oa.visible);
    assert_eq!(p.doc().selection(), &[b], "the copy is what you hold");
}

#[test]
fn duplicate_is_one_undo_step_and_redo_brings_back_the_same_ids() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let before = p.doc().clone();
    let b = p.duplicate_object(a).unwrap();
    let after = p.doc().clone();
    assert_eq!(p.undo_label(), Some("Duplicate"));

    assert!(p.undo());
    assert!(p.doc().object(b).is_none());
    assert_eq!(p.doc().objects().count(), before.objects().count());
    assert_eq!(p.doc().selection(), before.selection(), "selection goes back too");
    assert!(p.undo(), "the step before is the add, so the duplicate was exactly one step");
    assert!(p.redo());

    assert!(p.redo());
    assert_eq!(*p.doc(), after);
    assert!(p.doc().object(b).is_some());
}

#[test]
fn editing_the_copy_leaves_the_original_alone() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let b = p.duplicate_object(a).unwrap();
    let original = mesh_of(&p, a);
    p.edit_mesh(b, "Move", |e| {
        e.pos[0][0] += 5.0;
        Ok(())
    })
    .unwrap();
    assert!(Arc::ptr_eq(&original, &mesh_of(&p, a)));
    assert_ne!(mesh_of(&p, a).positions()[0], mesh_of(&p, b).positions()[0]);
}

#[test]
fn keyframes_are_copied_and_stay_independent() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Key", SetKey { id: a, frame: 1, value: Some(Vec3::ZERO) }).unwrap();
    p.execute("Key", SetKey { id: a, frame: 10, value: Some(Vec3::new(4.0, 0.0, 0.0)) }).unwrap();
    let b = p.duplicate_object(a).unwrap();
    assert_eq!(p.doc().animation(b), p.doc().animation(a));

    p.execute("Key", SetKey { id: b, frame: 10, value: None }).unwrap();
    assert_ne!(p.doc().animation(b), p.doc().animation(a));
    assert_eq!(p.doc().pose_at(a, 10).unwrap().translation, Vec3::new(4.0, 0.0, 0.0));
}

#[test]
fn a_copy_keeps_the_parent() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let child = p.add_mesh_object("Child", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(child, Some(a)).unwrap();
    let copy = p.duplicate_object(child).unwrap();
    assert_eq!(p.doc().object(copy).unwrap().parent, Some(a));
}

#[test]
fn cameras_and_lights_duplicate_too() {
    let mut p = Project::new();
    let cam = p.add_default_camera().unwrap();
    let copy = p.duplicate_object(cam).unwrap();
    assert!(matches!(p.doc().object(copy).unwrap().kind, ObjectKind::Camera(_)));
    assert_eq!(p.doc().object(copy).unwrap().name, "Camera.001");
}

#[test]
fn a_missing_object_is_refused_and_changes_nothing() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Delete", RemoveObject { id: a }).unwrap();
    let (rev, doc, undo) = (p.revision(), p.doc().clone(), p.undo_label().map(str::to_string));
    assert!(p.duplicate_object(a).is_err());
    assert_eq!(p.revision(), rev);
    assert_eq!(*p.doc(), doc);
    assert_eq!(p.undo_label().map(str::to_string), undo);
}

#[test]
fn unique_names_count_up_and_do_not_stack_suffixes() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    assert_eq!(p.doc().unique_name("Sphere"), "Sphere", "a free name is kept");
    assert_eq!(p.doc().unique_name("Cube"), "Cube.001");
    let b = p.duplicate_object(a).unwrap();
    assert_eq!(p.doc().object(b).unwrap().name, "Cube.001");
    let c = p.duplicate_object(b).unwrap();
    assert_eq!(p.doc().object(c).unwrap().name, "Cube.002", "not Cube.001.001");
    // A gap is filled before counting past it.
    p.execute("Rename", SetName { id: b, name: "Other".into() }).unwrap();
    assert_eq!(p.doc().unique_name("Cube"), "Cube.001");
    // A name that merely looks like a suffix is not one.
    assert_eq!(Document::default().unique_name("A.1"), "A.1");
}

/// The seam the GPU path will read: evaluating the scene hands out the document's own meshes, it does
/// not copy them. A deep copy per frame would make "draw the evaluated mesh" too slow for big meshes.
#[test]
fn evaluation_shares_meshes_with_the_document() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let b = p.duplicate_object(a).unwrap();
    let scene = evaluate_scene(p.doc());
    assert_eq!(scene.len(), 2);
    for e in &scene {
        let stored = mesh_of(&p, e.id);
        assert!(Arc::ptr_eq(e.geometry.mesh.as_ref().unwrap(), &stored), "{:?} was copied", e.id);
    }
    let _ = b;
}

#[test]
fn duplicate_selected_copies_all_in_one_step_with_unique_names() {
    use forge_core::ops::SetSelection;
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("Cube", Mesh::cube(2.0)).unwrap(); // same name on purpose
    p.execute("Sel", SetSelection { ids: vec![a, b] }).unwrap();
    let copies = p.duplicate_selected().unwrap();
    assert_eq!(copies.len(), 2);
    let mut names: Vec<_> = copies.iter().map(|c| p.doc().object(*c).unwrap().name.clone()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 2, "unique inside the batch: {names:?}");
    assert_eq!(p.doc().objects().count(), 4);
    assert_eq!(p.doc().selection().len(), 2);
    assert!(copies.iter().all(|c| p.doc().selection().contains(c)));
    assert!(p.undo());
    assert_eq!(p.doc().objects().count(), 2, "one step for both");
    assert_eq!(p.doc().selection(), &[a, b]);
    assert!(p.redo());
    assert_eq!(p.doc().objects().count(), 4);
}

#[test]
fn duplicate_selected_keeps_a_selected_group_together() {
    use forge_core::ops::SetSelection;
    let mut p = Project::new();
    let parent = p.add_mesh_object("Parent", Mesh::cube(1.0)).unwrap();
    let child = p.add_mesh_object("Child", Mesh::cube(1.0)).unwrap();
    let lone = p.add_mesh_object("Lone", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(child, Some(parent)).unwrap();
    p.reparent_keeping_world(lone, Some(parent)).unwrap();
    // Select the child first, then the parent: order of selection must not matter.
    p.execute("Sel", SetSelection { ids: vec![child, parent] }).unwrap();
    let copies = p.duplicate_selected().unwrap();
    let parent_copy = copies.iter().copied().find(|c| p.doc().object(*c).unwrap().parent.is_none()).unwrap();
    let child_copy = copies.iter().copied().find(|c| *c != parent_copy).unwrap();
    assert_eq!(p.doc().object(child_copy).unwrap().parent, Some(parent_copy), "under the copy, not the original");

    // A selected child whose parent is NOT selected stays under the original parent.
    p.execute("Sel", SetSelection { ids: vec![lone] }).unwrap();
    let c = p.duplicate_selected().unwrap()[0];
    assert_eq!(p.doc().object(c).unwrap().parent, Some(parent));
}

#[test]
fn duplicate_selected_with_nothing_selected_is_no_step() {
    use forge_core::ops::SetSelection;
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("Sel", SetSelection { ids: vec![] }).unwrap();
    let (rev, label) = (p.revision(), p.undo_label().map(str::to_string));
    assert_eq!(p.duplicate_selected().unwrap(), vec![]);
    assert_eq!(p.revision(), rev);
    assert_eq!(p.undo_label().map(str::to_string), label);
    let _ = a;
}

#[test]
fn duplicate_ops_change_nothing_until_run_and_match_duplicate_object() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let count = p.doc().objects().count();
    let (ops, copy) = p.duplicate_ops(a).unwrap();
    assert_eq!(p.doc().objects().count(), count, "building the ops does not touch the document");
    p.execute("Duplicate", forge_core::ops::Batch::new(ops)).unwrap();
    assert_eq!(p.doc().objects().count(), count + 1);
    assert_eq!(p.doc().object(copy).unwrap().name, "Cube.001");
    assert_ne!(p.mesh_id_of(a).unwrap(), p.mesh_id_of(copy).unwrap());
    assert!(p.doc().selection() != [copy], "the app keeps selection as session state, so the ops leave it alone");
}

#[test]
fn duplicate_ops_many_copies_all_keeps_pairs_and_unique_names_without_touching_the_document() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("Cube.001", Mesh::cube(1.0)).unwrap();
    let count = p.doc().objects().count();
    let (ops, pairs) = p.duplicate_ops_many(&[a, b]).unwrap();
    assert_eq!(p.doc().objects().count(), count, "building the ops does not touch the document");
    assert_eq!(pairs.len(), 2);
    assert!(pairs.iter().any(|(o, _)| *o == a) && pairs.iter().any(|(o, _)| *o == b));
    p.execute("Duplicate", forge_core::ops::Batch::new(ops)).unwrap();
    assert_eq!(p.doc().objects().count(), count + 2);
    let mut names: Vec<String> = p.doc().objects().map(|(_, o)| o.name.clone()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count + 2, "every name is unique, also inside the batch");
    for (orig, copy) in pairs {
        assert_ne!(p.mesh_id_of(orig).unwrap(), p.mesh_id_of(copy).unwrap());
    }
    assert!(p.undo());
    assert_eq!(p.doc().objects().count(), count, "all copies are one undo step");
}

#[test]
fn name_pool_gives_the_names_the_one_by_one_search_gave() {
    let mut p = Project::new();
    for n in ["Cube", "Cube.001", "Cube.003", "Sphere", "Sphere.002", "Lamp.007"] {
        p.add_mesh_object(n, Mesh::cube(1.0)).unwrap();
    }
    let sources = ["Cube", "Cube.001", "Cube", "Sphere", "Cube.003", "Sphere.002", "Lamp.007", "Lamp.007", "New", "New", "Cube"];
    let mut pool = p.doc().name_pool();
    let mut extra: Vec<String> = vec![];
    for s in sources {
        let old = p.doc().unique_name_avoiding(s, &extra);
        extra.push(old.clone());
        assert_eq!(pool.unique(s), old, "source {s}");
    }
}
