//! `Project::clear_parent` and `Project::ungroup` (headless).

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::SetTransform;
use forge_core::{ObjectId, OpError, Project, evaluate_scene, scene_bounds};

fn cube_at(p: &mut Project, name: &str, x: f32) -> ObjectId {
    let id = p.add_mesh_object(name, Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id, transform: Transform::from_translation(Vec3::new(x, 0.0, 0.0)) }).unwrap();
    id
}

fn bounds(p: &Project) -> (Vec3, Vec3) {
    scene_bounds(&evaluate_scene(p.doc()), None).unwrap()
}

fn close(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    a.0.abs_diff_eq(b.0, 1e-4) && a.1.abs_diff_eq(b.1, 1e-4)
}

#[test]
fn clear_parent_keeps_the_world_and_is_one_step() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let b = cube_at(&mut p, "B", 5.0);
    let c = cube_at(&mut p, "C", 9.0);
    p.reparent_keeping_world(b, Some(a)).unwrap();
    p.reparent_keeping_world(c, Some(a)).unwrap();
    p.execute("Move", SetTransform { id: a, transform: Transform { translation: Vec3::new(1.0, 2.0, 0.0), rotation: Quat::from_rotation_z(0.7), scale: Vec3::splat(2.0) } }).unwrap();
    let before = bounds(&p);
    p.clear_parent(&[b, c, b, a, ObjectId(777)]).unwrap();
    assert!(p.doc().object(b).unwrap().parent.is_none() && p.doc().object(c).unwrap().parent.is_none());
    assert!(close(bounds(&p), before));
    assert!(p.undo());
    assert_eq!(p.doc().object(b).unwrap().parent, Some(a));
    assert!(close(bounds(&p), before));
}

#[test]
fn clear_parent_with_nothing_to_do_is_no_step() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let rev = p.revision();
    p.clear_parent(&[a]).unwrap();
    p.clear_parent(&[]).unwrap();
    assert_eq!(p.revision(), rev);
}

#[test]
fn ungroup_undoes_group() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let b = cube_at(&mut p, "B", 10.0);
    let before = bounds(&p);
    let g = p.group_objects(&[a, b], "Group").unwrap().unwrap();
    p.execute("Move", SetTransform { id: g, transform: Transform { translation: Vec3::new(5.0, 0.0, 0.0), rotation: Quat::from_rotation_z(0.3), scale: Vec3::ONE } }).unwrap();
    let moved = bounds(&p);
    p.ungroup(g).unwrap();
    assert!(p.doc().object(g).is_none());
    assert!(p.doc().object(a).unwrap().parent.is_none() && p.doc().object(b).unwrap().parent.is_none());
    assert!(close(bounds(&p), moved));
    assert_eq!(p.doc().selection(), &[a, b]);
    assert!(p.undo());
    assert!(p.doc().object(g).is_some() && p.doc().object(a).unwrap().parent == Some(g));
    let _ = before;
}

#[test]
fn ungroup_moves_children_to_the_empties_parent() {
    let mut p = Project::new();
    let top = p.add_empty("Top", Vec3::new(3.0, 0.0, 0.0)).unwrap();
    let mid = p.add_empty("Mid", Vec3::new(8.0, 0.0, 0.0)).unwrap();
    let a = cube_at(&mut p, "A", 12.0);
    p.reparent_keeping_world(mid, Some(top)).unwrap();
    p.reparent_keeping_world(a, Some(mid)).unwrap();
    let a_world = p.doc().world_matrix(a).unwrap();
    p.ungroup(mid).unwrap();
    assert_eq!(p.doc().object(a).unwrap().parent, Some(top));
    assert!(p.doc().world_matrix(a).unwrap().abs_diff_eq(a_world, 1e-4));
}

#[test]
fn ungroup_refuses_a_mesh_and_a_missing_object() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let before = p.doc().clone();
    assert!(matches!(p.ungroup(a), Err(OpError::EditRefused(_))));
    assert!(matches!(p.ungroup(ObjectId(555)), Err(OpError::MissingObject(_))));
    assert_eq!(*p.doc(), before);
}
