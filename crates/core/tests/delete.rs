//! `Project::delete_selected` with parents and children (headless): any selection order works, a child
//! that is not deleted keeps its place in the world, and the whole delete is one undo step.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetSelection, SetTransform};
use forge_core::{ObjectId, Project, evaluate_scene, scene_bounds};

fn at(x: f32) -> Transform {
    Transform::from_translation(Vec3::new(x, 0.0, 0.0))
}

/// root(0) <- mid(10) <- leaf(100): world offsets add up.
fn chain() -> (Project, ObjectId, ObjectId, ObjectId) {
    let mut p = Project::new();
    let root = p.add_mesh_object("Root", Mesh::cube(1.0)).unwrap();
    let mid = p.add_mesh_object("Mid", Mesh::cube(1.0)).unwrap();
    let leaf = p.add_mesh_object("Leaf", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(mid, Some(root)).unwrap();
    p.reparent_keeping_world(leaf, Some(mid)).unwrap();
    p.execute("Move", SetTransform { id: root, transform: at(0.0) }).unwrap();
    p.execute("Move", SetTransform { id: mid, transform: at(10.0) }).unwrap();
    p.execute("Move", SetTransform { id: leaf, transform: at(100.0) }).unwrap();
    (p, root, mid, leaf)
}

fn select(p: &mut Project, ids: &[ObjectId]) {
    p.execute("Select", SetSelection { ids: ids.to_vec() }).unwrap();
}

fn world_x(p: &Project, id: ObjectId) -> f32 {
    p.doc().world_matrix(id).unwrap().transform_point3(Vec3::ZERO).x
}

#[test]
fn a_selected_parent_and_child_delete_together_in_any_order() {
    for order in [[0, 1], [1, 0]] {
        let (mut p, _root, mid, leaf) = chain();
        let ids = [mid, leaf];
        select(&mut p, &[ids[order[0]], ids[order[1]]]);
        p.delete_selected().unwrap();
        assert!(p.doc().object(mid).is_none() && p.doc().object(leaf).is_none());
    }
}

#[test]
fn deleting_a_parent_keeps_its_children_where_they_were() {
    let (mut p, root, mid, leaf) = chain();
    assert_eq!(world_x(&p, leaf), 110.0);
    select(&mut p, &[mid]);
    p.delete_selected().unwrap();
    assert!(p.doc().object(mid).is_none());
    assert_eq!(p.doc().object(leaf).unwrap().parent, Some(root), "moves up to the nearest surviving ancestor");
    assert!((world_x(&p, leaf) - 110.0).abs() < 1e-4, "did not move in the world");
}

#[test]
fn a_child_under_a_deleted_top_level_parent_becomes_top_level_and_keeps_its_world_place() {
    let (mut p, root, mid, _leaf) = chain();
    p.execute("Move", SetTransform { id: root, transform: Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation: Quat::from_rotation_z(0.5), scale: Vec3::splat(2.0) } }).unwrap();
    let before = world_x(&p, mid);
    let m_before = p.doc().world_matrix(mid).unwrap();
    select(&mut p, &[root]);
    p.delete_selected().unwrap();
    assert_eq!(p.doc().object(mid).unwrap().parent, None);
    assert!(p.doc().world_matrix(mid).unwrap().abs_diff_eq(m_before, 1e-4));
    assert!((world_x(&p, mid) - before).abs() < 1e-4);
}

#[test]
fn deleting_a_whole_chain_but_the_middle_survivor_is_one_undo_step() {
    let (mut p, root, mid, leaf) = chain();
    let bounds = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    select(&mut p, &[root, leaf]);
    p.delete_selected().unwrap();
    assert_eq!(p.doc().object(mid).unwrap().parent, None);
    assert!(p.undo(), "one step undoes the lot");
    for id in [root, mid, leaf] {
        assert!(p.doc().object(id).is_some());
    }
    assert_eq!(p.doc().object(mid).unwrap().parent, Some(root), "the old parent is back");
    assert_eq!(scene_bounds(&evaluate_scene(p.doc()), None).unwrap(), bounds);
    assert!(p.redo());
    assert!(p.doc().object(root).is_none() && p.doc().object(leaf).is_none());
}

#[test]
fn an_empty_selection_is_no_step() {
    let (mut p, ..) = chain();
    select(&mut p, &[]);
    let rev = p.revision();
    p.delete_selected().unwrap();
    assert_eq!(p.revision(), rev);
}

#[test]
fn a_delete_that_cannot_keep_a_skewed_child_refuses_and_changes_nothing() {
    let (mut p, root, mid, leaf) = chain();
    // Rotated child under a parent that is scaled unevenly: deleting `mid` would have to skew `leaf`.
    p.execute("Move", SetTransform { id: mid, transform: Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::new(1.0, 4.0, 1.0) } }).unwrap();
    p.execute("Move", SetTransform { id: leaf, transform: Transform { translation: Vec3::ZERO, rotation: Quat::from_rotation_z(0.7), scale: Vec3::ONE } }).unwrap();
    select(&mut p, &[mid]);
    let before = p.doc().clone();
    assert!(matches!(p.delete_selected(), Err(forge_core::OpError::CannotKeepWorld(_))));
    assert_eq!(*p.doc(), before);
    let _ = root;
}
