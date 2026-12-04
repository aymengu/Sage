//! `Project::reparent_keeping_world`: the outliner's drag-to-reparent (README step 6) moves nothing on screen.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Mat4, Quat, Vec3};
use forge_core::ops::{SetParent, SetTransform};
use forge_core::{ObjectId, OpError, Project};

fn two() -> (Project, ObjectId, ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    (p, a, b)
}

fn place(p: &mut Project, id: ObjectId, t: Transform) {
    p.execute("place", SetTransform { id, transform: t }).unwrap();
    p.clear_history();
}

fn world(p: &Project, id: ObjectId) -> Mat4 {
    p.doc().world_matrix(id).unwrap()
}

#[test]
fn the_object_keeps_its_world_matrix_under_a_moved_rotated_scaled_parent() {
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::new(3.0, -2.0, 1.0), rotation: Quat::from_rotation_z(0.7), scale: Vec3::splat(2.0) });
    place(&mut p, b, Transform::from_translation(Vec3::new(1.0, 1.0, 1.0)));
    let before = world(&p, b);
    p.reparent_keeping_world(b, Some(a)).unwrap();
    assert_eq!(p.doc().object(b).unwrap().parent, Some(a));
    assert!(world(&p, b).abs_diff_eq(before, 1e-4), "moved on screen: {:?} vs {:?}", world(&p, b), before);
}

#[test]
fn unparenting_also_keeps_the_world_matrix() {
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::new(5.0, 0.0, 0.0), rotation: Quat::from_rotation_x(0.4), scale: Vec3::splat(0.5) });
    p.execute("p", SetParent { id: b, parent: Some(a) }).unwrap();
    p.clear_history();
    let before = world(&p, b);
    p.reparent_keeping_world(b, None).unwrap();
    assert_eq!(p.doc().object(b).unwrap().parent, None);
    assert!(world(&p, b).abs_diff_eq(before, 1e-4));
}

#[test]
fn it_is_one_undo_step_and_undo_restores_parent_and_transform() {
    let (mut p, a, b) = two();
    place(&mut p, a, Transform::from_translation(Vec3::new(4.0, 0.0, 0.0)));
    let doc_before = p.doc().clone();
    p.reparent_keeping_world(b, Some(a)).unwrap();
    assert_eq!(p.undo_label(), Some("Reparent"));
    assert!(p.undo());
    assert_eq!(p.doc(), &doc_before);
    assert!(!p.can_undo(), "exactly one step");
    assert!(p.redo());
    assert_eq!(p.doc().object(b).unwrap().parent, Some(a));
}

#[test]
fn a_cycle_or_a_missing_object_is_refused_and_changes_nothing() {
    let (mut p, a, b) = two();
    p.execute("p", SetParent { id: b, parent: Some(a) }).unwrap();
    p.clear_history();
    let doc_before = p.doc().clone();
    let rev = p.revision();
    assert_eq!(p.reparent_keeping_world(a, Some(b)), Err(OpError::WouldCycle(a)));
    assert_eq!(p.reparent_keeping_world(a, Some(a)), Err(OpError::WouldCycle(a)));
    let gone = ObjectId(9999);
    assert_eq!(p.reparent_keeping_world(gone, Some(a)), Err(OpError::MissingObject(gone)));
    assert_eq!(p.reparent_keeping_world(a, Some(gone)), Err(OpError::MissingObject(gone)));
    assert_eq!(p.doc(), &doc_before);
    assert_eq!(p.revision(), rev);
    assert!(!p.can_undo());
}

#[test]
fn a_rotated_child_under_a_non_uniformly_scaled_parent_is_refused_not_skewed() {
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::new(1.0, 4.0, 1.0) });
    place(&mut p, b, Transform { translation: Vec3::ZERO, rotation: Quat::from_rotation_z(0.8), scale: Vec3::ONE });
    let doc_before = p.doc().clone();
    assert_eq!(p.reparent_keeping_world(b, Some(a)), Err(OpError::CannotKeepWorld(b)));
    assert_eq!(p.doc(), &doc_before);
    assert!(!p.can_undo());
}

#[test]
fn a_parent_scaled_to_nothing_is_refused() {
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::new(1.0, 0.0, 1.0) });
    assert_eq!(p.reparent_keeping_world(b, Some(a)), Err(OpError::CannotKeepWorld(b)));
}

#[test]
fn the_objects_children_follow_it_and_keep_their_own_world_place() {
    let (mut p, a, b) = two();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    place(&mut p, a, Transform { translation: Vec3::new(2.0, 0.0, 0.0), rotation: Quat::from_rotation_y(0.5), scale: Vec3::splat(3.0) });
    p.execute("p", SetParent { id: c, parent: Some(b) }).unwrap();
    p.clear_history();
    let (wb, wc) = (world(&p, b), world(&p, c));
    p.reparent_keeping_world(b, Some(a)).unwrap();
    assert!(world(&p, b).abs_diff_eq(wb, 1e-4));
    assert!(world(&p, c).abs_diff_eq(wc, 1e-4), "the child of the moved object must not jump");
}

#[test]
fn position_keys_follow_so_the_animated_pose_keeps_its_world_place_and_undo_restores_them() {
    use forge_core::ops::SetKey;
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::new(2.0, 1.0, 0.0), rotation: Quat::from_rotation_z(0.6), scale: Vec3::splat(2.0) });
    for (f, v) in [(1, Vec3::new(0.0, 0.0, 0.0)), (10, Vec3::new(4.0, -1.0, 2.0))] {
        p.execute("k", SetKey { id: b, frame: f, value: Some(v) }).unwrap();
    }
    p.clear_history();
    let keys_before = p.doc().animation(b).cloned();
    let at = |p: &Project, f| p.doc().world_matrix_at(b, f).unwrap();
    let (w1, w10, w5) = (at(&p, 1), at(&p, 10), at(&p, 5));
    p.reparent_keeping_world(b, Some(a)).unwrap();
    for (f, w) in [(1, w1), (5, w5), (10, w10)] {
        assert!(at(&p, f).abs_diff_eq(w, 1e-3), "frame {f} jumped");
    }
    assert!(p.undo());
    assert_eq!(p.doc().animation(b).cloned(), keys_before);
    assert!(!p.can_undo());
}

#[test]
fn reparent_ops_run_by_the_caller_do_the_same_as_reparent_keeping_world() {
    // The app runs these through its own Timeline step (outliner drag), so it must match exactly.
    let (mut p, a, b) = two();
    place(&mut p, a, Transform { translation: Vec3::new(3.0, -2.0, 1.0), rotation: Quat::from_rotation_z(0.7), scale: Vec3::splat(2.0) });
    place(&mut p, b, Transform::from_translation(Vec3::new(1.0, 1.0, 1.0)));
    let before = world(&p, b);
    let ops = p.reparent_ops(b, Some(a)).unwrap();
    p.execute_boxed("Reparent", Box::new(forge_core::ops::Batch::new(ops))).unwrap();
    assert_eq!(p.doc().object(b).unwrap().parent, Some(a));
    assert!(world(&p, b).abs_diff_eq(before, 1e-4));
    assert!(p.undo());
    assert_eq!(p.doc().object(b).unwrap().parent, None);
    assert!(world(&p, b).abs_diff_eq(before, 1e-4));
    // A cycle: the ops are made, but running them is refused and changes nothing (the app asks `can_parent` first).
    p.execute("p", SetParent { id: b, parent: Some(a) }).unwrap();
    let cyc = p.reparent_ops(a, Some(b)).unwrap();
    assert!(p.execute_boxed("Reparent", Box::new(forge_core::ops::Batch::new(cyc))).is_err());
    assert_eq!(p.doc().object(a).unwrap().parent, None);
}
