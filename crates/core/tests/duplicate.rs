//! `Project::duplicate_object` and `Document::unique_name` (README step 6 groundwork: the app needs
//! more than one mesh object, and Shift+D is how a second one appears). Also pins that evaluation
//! shares meshes instead of copying them, which the GPU path will rely on.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::{RemoveObject, SetKey, SetName, SetRole, SetTransform, SetVisible};
use forge_core::{Document, ObjectKind, ObjectRole, Project, evaluate_scene};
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
fn the_endless_world_role_is_not_copied_and_the_parent_is() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let child = p.add_mesh_object("Child", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(child, Some(a)).unwrap();
    p.execute("World", SetRole { id: child, role: ObjectRole::EndlessWorld }).unwrap();
    let copy = p.duplicate_object(child).unwrap();
    assert_eq!(p.doc().object(copy).unwrap().role, ObjectRole::Normal);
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
