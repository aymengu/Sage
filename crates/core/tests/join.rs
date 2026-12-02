//! `Project::join_objects` / `join_selected` (Ctrl J, headless): several mesh objects become one,
//! each keeping its place in the world, as one undo step.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetKey, SetParent, SetSelection, SetTransform};
use forge_core::{ObjectId, OpError, Project, evaluate_scene, scene_bounds};

fn at(x: f32) -> Transform {
    Transform::from_translation(Vec3::new(x, 0.0, 0.0))
}

fn put(p: &mut Project, id: ObjectId, t: Transform) {
    p.execute("Move", SetTransform { id, transform: t }).unwrap();
}

fn three() -> (Project, ObjectId, ObjectId, ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    put(&mut p, a, at(-5.0));
    put(&mut p, b, at(0.0));
    put(&mut p, c, at(5.0));
    (p, a, b, c)
}

fn mesh_counts(p: &Project, id: ObjectId) -> (usize, usize) {
    let m = p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap();
    m.validate().unwrap();
    (m.positions().len(), m.face_count())
}

#[test]
fn joined_meshes_keep_their_place_in_the_world() {
    let (mut p, a, b, c) = three();
    let before = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    p.join_objects(b, &[a, c]).unwrap();
    assert!(p.doc().object(a).is_none() && p.doc().object(c).is_none(), "the joined objects are gone");
    assert!(p.doc().object(b).is_some());
    let scene = evaluate_scene(p.doc());
    assert_eq!(scene.len(), 1);
    let after = scene_bounds(&scene, None).unwrap();
    assert!((after.0 - before.0).abs().max_element() < 1e-4 && (after.1 - before.1).abs().max_element() < 1e-4, "{before:?} {after:?}");
    assert_eq!(mesh_counts(&p, b), (24, 18), "three cubes: 8 vertices and 6 faces each");
    assert_eq!(p.doc().selection(), &[b]);
}

#[test]
fn the_active_objects_own_transform_is_respected() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    put(&mut p, a, Transform { translation: Vec3::new(10.0, 0.0, 0.0), rotation: Quat::from_rotation_z(0.7), scale: Vec3::new(2.0, 2.0, 2.0) });
    put(&mut p, b, at(-3.0));
    let before = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    p.join_objects(a, &[b]).unwrap();
    let after = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    assert!((after.0 - before.0).abs().max_element() < 1e-3 && (after.1 - before.1).abs().max_element() < 1e-3, "{before:?} {after:?}");
    assert_eq!(p.doc().object(a).unwrap().transform, Transform { translation: Vec3::new(10.0, 0.0, 0.0), rotation: Quat::from_rotation_z(0.7), scale: Vec3::new(2.0, 2.0, 2.0) }, "active keeps its transform");
}

#[test]
fn join_is_one_undo_step_and_undo_brings_everything_back() {
    let (mut p, a, b, c) = three();
    p.execute("Key", SetKey { id: a, frame: 3, value: Some(Vec3::new(1.0, 2.0, 3.0)) }).unwrap();
    let before = p.doc().clone();
    let steps = p.undo_label().map(str::to_string);
    p.join_objects(b, &[a, c]).unwrap();
    assert_eq!(p.undo_label(), Some("Join"));
    assert!(p.undo());
    assert_eq!(p.undo_label().map(str::to_string), steps, "exactly one step was added");
    assert!(p.doc().object(a).is_some() && p.doc().object(c).is_some());
    assert_eq!(p.doc().animation(a), before.animation(a), "the keys of a joined object come back");
    assert_eq!(mesh_counts(&p, b).0, 8, "b has its own mesh again");
    assert!(p.redo());
    assert!(p.doc().object(a).is_none());
}

#[test]
fn join_selected_uses_the_selection_and_nothing_is_a_no_op() {
    let (mut p, a, b, c) = three();
    p.execute("Select", SetSelection { ids: vec![a, b, c] }).unwrap();
    p.join_selected(c).unwrap();
    assert_eq!(evaluate_scene(p.doc()).len(), 1);
    assert!(p.doc().object(c).is_some() && p.doc().object(a).is_none());
    let steps = p.undo_label().map(str::to_string);
    p.join_objects(c, &[]).unwrap();
    assert_eq!(p.undo_label().map(str::to_string), steps, "no step for nothing");
}

#[test]
fn joining_refuses_cleanly_and_changes_nothing() {
    let (mut p, a, b, c) = three();
    let cam = p.add_default_camera().unwrap();
    let before = p.doc().clone();
    let rev = p.revision();
    assert!(matches!(p.join_objects(b, &[b]), Err(OpError::EditRefused(_))), "itself");
    assert!(matches!(p.join_objects(b, &[cam]), Err(OpError::NotAMesh(_))), "a camera");
    assert!(matches!(p.join_objects(cam, &[a]), Err(OpError::NotAMesh(_))), "into a camera");
    assert!(matches!(p.join_objects(b, &[ObjectId(9999)]), Err(OpError::MissingObject(_))));
    // c is a child of a: joining a would orphan c.
    p.execute("Parent", SetParent { id: c, parent: Some(a) }).unwrap();
    let rev = p.revision().max(rev);
    assert!(matches!(p.join_objects(b, &[a]), Err(OpError::HasChildren(_))));
    assert_eq!(p.revision(), rev, "a refusal records nothing");
    // Both parent and child joined together is fine.
    p.join_objects(b, &[a, c]).unwrap();
    assert!(p.doc().object(a).is_none() && p.doc().object(c).is_none());
    let _ = before;
}

#[test]
fn an_active_scaled_to_nothing_cannot_take_the_others_in() {
    let (mut p, a, b, _) = three();
    put(&mut p, b, Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ZERO });
    assert!(matches!(p.join_objects(b, &[a]), Err(OpError::CannotKeepWorld(_))));
}
