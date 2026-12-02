//! `Project::add_empty` and `Project::group_objects` (headless).

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetKey, SetTransform};
use forge_core::{ObjectId, ObjectKind, Project, evaluate_scene, scene_bounds};

fn cube_at(p: &mut Project, name: &str, x: f32) -> ObjectId {
    let id = p.add_mesh_object(name, Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id, transform: Transform::from_translation(Vec3::new(x, 0.0, 0.0)) }).unwrap();
    id
}

#[test]
fn an_empty_is_one_step_with_a_unique_name() {
    let mut p = Project::new();
    let a = p.add_empty("Empty", Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let b = p.add_empty("Empty", Vec3::ZERO).unwrap();
    assert!(matches!(p.doc().object(a).unwrap().kind, ObjectKind::Empty));
    assert_eq!(p.doc().object(b).unwrap().name, "Empty.001");
    assert_eq!(p.doc().selection(), &[b]);
    assert!(p.undo());
    assert!(p.doc().object(b).is_none() && p.doc().object(a).is_some());
}

#[test]
fn grouping_puts_the_empty_in_the_middle_and_moves_nothing() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let b = cube_at(&mut p, "B", 10.0);
    p.execute("Rot", SetTransform { id: b, transform: Transform { translation: Vec3::new(10.0, 0.0, 0.0), rotation: Quat::from_rotation_z(0.9), scale: Vec3::new(2.0, 2.0, 2.0) } }).unwrap();
    let before = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    let g = p.group_objects(&[a, b], "Group").unwrap().unwrap();
    assert_eq!(p.doc().object(g).unwrap().transform.translation, Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(p.doc().object(a).unwrap().parent, Some(g));
    assert_eq!(p.doc().object(b).unwrap().parent, Some(g));
    let after = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    assert!(after.0.abs_diff_eq(before.0, 1e-4) && after.1.abs_diff_eq(before.1, 1e-4));
    assert_eq!(p.doc().selection(), &[g]);
    // moving the group moves both
    p.execute("Move", SetTransform { id: g, transform: Transform::from_translation(Vec3::new(5.0, 7.0, 0.0)) }).unwrap();
    assert!((p.doc().world_matrix(a).unwrap().transform_point3(Vec3::ZERO).y - 7.0).abs() < 1e-4);
    assert!(p.undo() && p.undo());
    assert!(p.doc().object(g).is_none() && p.doc().object(a).unwrap().parent.is_none());
}

#[test]
fn only_the_top_objects_are_reparented_and_keys_follow() {
    let mut p = Project::new();
    let a = cube_at(&mut p, "A", 0.0);
    let c = cube_at(&mut p, "C", 4.0);
    p.reparent_keeping_world(c, Some(a)).unwrap();
    let d = cube_at(&mut p, "D", 20.0);
    p.execute("Key", SetKey { id: d, frame: 1, value: Some(Vec3::new(20.0, 0.0, 0.0)) }).unwrap();
    let key_world = Vec3::new(20.0, 0.0, 0.0);
    let g = p.group_objects(&[c, a, d, a, ObjectId(9999)], "Group").unwrap().unwrap();
    assert_eq!(p.doc().object(c).unwrap().parent, Some(a), "c keeps its own parent");
    assert_eq!(p.doc().object(a).unwrap().parent, Some(g));
    let centre = p.doc().object(g).unwrap().transform.translation;
    assert!((centre.x - 10.0).abs() < 1e-4, "average of the top objects a (0) and d (20)");
    let key = p.doc().animation(d).unwrap().sample_position(1).unwrap();
    assert!((key + centre).abs_diff_eq(key_world, 1e-4), "the key is now relative to the group");
}

#[test]
fn nothing_to_group_is_no_step() {
    let mut p = Project::new();
    let rev = p.revision();
    assert_eq!(p.group_objects(&[], "Group").unwrap(), None);
    assert_eq!(p.group_objects(&[ObjectId(42)], "Group").unwrap(), None);
    assert_eq!(p.revision(), rev);
}
