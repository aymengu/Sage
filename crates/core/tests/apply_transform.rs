//! `Project::apply_transform` (Ctrl A, headless): the transform moves into the mesh, nothing moves in
//! the world, children keep their place, one undo step.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetKey, SetTransform};
use forge_core::{OpError, Project, evaluate_scene, scene_bounds};

fn tr(t: Vec3, r: Quat, s: Vec3) -> Transform {
    Transform { translation: t, rotation: r, scale: s }
}

fn bounds(p: &Project) -> (Vec3, Vec3) {
    scene_bounds(&evaluate_scene(p.doc()), None).unwrap()
}

fn close(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    a.0.abs_diff_eq(b.0, 1e-4) && a.1.abs_diff_eq(b.1, 1e-4)
}

#[test]
fn the_transform_goes_into_the_mesh_and_nothing_moves() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::new(3.0, 1.0, 0.0), Quat::from_rotation_z(0.6), Vec3::new(2.0, 1.0, 0.5)) }).unwrap();
    let before = bounds(&p);
    p.apply_transform(a).unwrap();
    assert_eq!(p.doc().object(a).unwrap().transform, Transform::IDENTITY);
    assert!(close(bounds(&p), before));
    p.doc().mesh(p.mesh_id_of(a).unwrap()).unwrap().validate().unwrap();
    assert!(p.undo());
    assert!(close(bounds(&p), before));
    assert_ne!(p.doc().object(a).unwrap().transform, Transform::IDENTITY);
}

#[test]
fn a_mirroring_scale_keeps_the_surface_facing_outward() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::ZERO, Quat::IDENTITY, Vec3::new(-1.0, 1.0, 1.0)) }).unwrap();
    p.apply_transform(a).unwrap();
    let m = p.doc().mesh(p.mesh_id_of(a).unwrap()).unwrap();
    let c = m.positions().iter().fold(Vec3::ZERO, |s, v| s + *v) / m.positions().len() as f32;
    for f in m.iter_faces() {
        let pts: Vec<Vec3> = f.iter().map(|&i| m.positions()[i as usize]).collect();
        let n = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        let mid = pts.iter().fold(Vec3::ZERO, |s, v| s + *v) / pts.len() as f32;
        assert!(n.dot(mid - c) > 0.0, "face points inward");
    }
}

#[test]
fn children_and_their_keys_keep_their_world_place() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(c, Some(a)).unwrap();
    p.execute("Move", SetTransform { id: c, transform: tr(Vec3::new(1.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE) }).unwrap();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::new(0.0, 5.0, 0.0), Quat::from_rotation_z(1.0), Vec3::splat(3.0)) }).unwrap();
    let before = bounds(&p);
    let c_world = p.doc().world_matrix(c).unwrap();
    p.apply_transform(a).unwrap();
    assert!(close(bounds(&p), before));
    assert!(p.doc().world_matrix(c).unwrap().abs_diff_eq(c_world, 1e-4));
    assert_eq!(p.doc().object(c).unwrap().parent, Some(a));
}

#[test]
fn identity_is_no_step_and_refusals_change_nothing() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let rev = p.revision();
    p.apply_transform(a).unwrap();
    assert_eq!(p.revision(), rev);

    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::X, Quat::IDENTITY, Vec3::ONE) }).unwrap();
    p.execute("Key", SetKey { id: a, frame: 1, value: Some(Vec3::X) }).unwrap();
    let before = p.doc().clone();
    assert!(matches!(p.apply_transform(a), Err(OpError::EditRefused(_))));
    assert_eq!(*p.doc(), before);

    let mut q = Project::new();
    let b = q.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    q.execute("Move", SetTransform { id: b, transform: tr(Vec3::ZERO, Quat::IDENTITY, Vec3::new(1.0, 0.0, 1.0)) }).unwrap();
    assert!(matches!(q.apply_transform(b), Err(OpError::CannotKeepWorld(_))));
    let cam = q.add_default_camera().unwrap();
    assert!(matches!(q.apply_transform(cam), Err(OpError::NotAMesh(_))));
}

#[test]
fn a_skewed_child_refuses_the_whole_apply() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(c, Some(a)).unwrap();
    p.execute("Move", SetTransform { id: c, transform: tr(Vec3::ZERO, Quat::from_rotation_z(0.7), Vec3::ONE) }).unwrap();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::ZERO, Quat::IDENTITY, Vec3::new(1.0, 4.0, 1.0)) }).unwrap();
    let before = p.doc().clone();
    assert!(matches!(p.apply_transform(a), Err(OpError::CannotKeepWorld(_))));
    assert_eq!(*p.doc(), before);
}
