//! `Project::separate_loose_parts` (P, headless): one object per connected piece, one undo step.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetKey, SetTransform};
use forge_core::{OpError, Project, evaluate_scene, scene_bounds};

/// Two cubes in one mesh (via join), the second 10 units to the right.
fn two_cubes() -> (Project, forge_core::ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("Other", Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id: b, transform: Transform::from_translation(Vec3::new(10.0, 0.0, 0.0)) }).unwrap();
    p.join_objects(a, &[b]).unwrap();
    p.clear_history();
    (p, a)
}

fn counts(p: &Project, id: forge_core::ObjectId) -> (usize, usize) {
    let m = p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap();
    m.validate().unwrap();
    (m.positions().len(), m.face_count())
}

#[test]
fn two_pieces_become_two_objects_and_nothing_moves() {
    let (mut p, a) = two_cubes();
    p.execute("Move", SetTransform { id: a, transform: Transform { translation: Vec3::new(0.0, 2.0, 0.0), rotation: Quat::from_rotation_z(0.4), scale: Vec3::splat(2.0) } }).unwrap();
    let before = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    let made = p.separate_loose_parts(a).unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(counts(&p, a), (8, 6));
    assert_eq!(counts(&p, made[0]), (8, 6));
    assert_eq!(p.doc().object(made[0]).unwrap().transform, p.doc().object(a).unwrap().transform);
    assert_eq!(p.doc().object(made[0]).unwrap().name, "Cube.001");
    let after = scene_bounds(&evaluate_scene(p.doc()), None).unwrap();
    assert!(after.0.abs_diff_eq(before.0, 1e-4) && after.1.abs_diff_eq(before.1, 1e-4));
    assert_eq!(p.doc().selection(), &[a, made[0]]);
}

#[test]
fn it_is_one_undo_step() {
    let (mut p, a) = two_cubes();
    let made = p.separate_loose_parts(a).unwrap();
    assert!(p.undo());
    assert!(p.doc().object(made[0]).is_none());
    assert_eq!(counts(&p, a), (16, 12));
    assert!(p.redo());
    assert!(p.doc().object(made[0]).is_some());
}

#[test]
fn one_piece_is_no_step() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let rev = p.revision();
    assert!(p.separate_loose_parts(a).unwrap().is_empty());
    assert_eq!(p.revision(), rev);
}

#[test]
fn keys_are_copied_and_non_meshes_are_refused() {
    let (mut p, a) = two_cubes();
    p.execute("Key", SetKey { id: a, frame: 1, value: Some(Vec3::X) }).unwrap();
    let made = p.separate_loose_parts(a).unwrap();
    assert!(p.doc().animation(made[0]).is_some_and(|k| !k.is_empty()));
    let cam = p.add_default_camera().unwrap();
    assert!(matches!(p.separate_loose_parts(cam), Err(OpError::NotAMesh(_))));
}

#[test]
fn three_pieces_keep_their_order_and_creases_follow() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let mut ids = vec![];
    for x in [10.0, 20.0] {
        let o = p.add_mesh_object("T", Mesh::cube(1.0)).unwrap();
        p.execute("Move", SetTransform { id: o, transform: Transform::from_translation(Vec3::new(x, 0.0, 0.0)) }).unwrap();
        ids.push(o);
    }
    p.join_objects(a, &ids).unwrap();
    p.edit_mesh(a, "Crease", |e| {
        let f = &e.faces[12]; // first face of the third cube
        let (x, y) = (f[0].min(f[1]), f[0].max(f[1]));
        e.creases.insert((x, y), 0.5);
        Ok(())
    })
    .unwrap();
    let made = p.separate_loose_parts(a).unwrap();
    assert_eq!(made.len(), 2);
    let third = forge_core::geometry::EditMesh::from_mesh(p.doc().mesh(p.mesh_id_of(made[1]).unwrap()).unwrap());
    assert_eq!(third.creases.len(), 1);
    assert_eq!(*third.creases.values().next().unwrap(), 0.5);
    assert!(third.pos.iter().all(|v| v[0] > 18.0), "the last piece is the farthest cube");
    let first = forge_core::geometry::EditMesh::from_mesh(p.doc().mesh(p.mesh_id_of(a).unwrap()).unwrap());
    assert!(first.creases.is_empty());
}
