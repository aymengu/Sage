//! `Project::set_origin_to_geometry` (headless): the origin moves to the middle of the mesh, nothing moves
//! in the world, children keep their place, one undo step.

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

/// A cube whose vertices sit 5 units off the origin.
fn off_centre() -> (Project, forge_core::ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let off = Vec3::new(5.0, 0.0, 2.0);
    p.edit_mesh(a, "Offset", |e| {
        for v in e.pos.iter_mut() {
            *v = (Vec3::from_array(*v) + off).to_array();
        }
        Ok(())
    })
    .unwrap();
    (p, a)
}

#[test]
fn the_origin_moves_and_the_world_does_not() {
    let (mut p, a) = off_centre();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::new(1.0, 1.0, 0.0), Quat::from_rotation_z(0.8), Vec3::new(2.0, 1.0, 3.0)) }).unwrap();
    let before = bounds(&p);
    p.set_origin_to_geometry(a).unwrap();
    assert!(close(bounds(&p), before));
    let m = p.doc().mesh(p.mesh_id_of(a).unwrap()).unwrap();
    let mid = m.positions().iter().fold(Vec3::ZERO, |s, v| s + *v) / m.positions().len() as f32;
    assert!(mid.length() < 1e-4, "the mesh is centred on its origin");
    assert!(p.undo());
    assert!(close(bounds(&p), before));
}

#[test]
fn children_keep_their_world_place() {
    let (mut p, a) = off_centre();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.reparent_keeping_world(c, Some(a)).unwrap();
    p.execute("Move", SetTransform { id: a, transform: tr(Vec3::new(0.0, 3.0, 0.0), Quat::from_rotation_x(0.5), Vec3::splat(2.0)) }).unwrap();
    let c_world = p.doc().world_matrix(c).unwrap();
    p.set_origin_to_geometry(a).unwrap();
    assert!(p.doc().world_matrix(c).unwrap().abs_diff_eq(c_world, 1e-4));
}

#[test]
fn centred_is_no_step_and_refusals_change_nothing() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let rev = p.revision();
    p.set_origin_to_geometry(a).unwrap();
    assert_eq!(p.revision(), rev);

    let (mut q, b) = off_centre();
    q.execute("Key", SetKey { id: b, frame: 1, value: Some(Vec3::X) }).unwrap();
    let before = q.doc().clone();
    assert!(matches!(q.set_origin_to_geometry(b), Err(OpError::EditRefused(_))));
    assert_eq!(*q.doc(), before);

    let cam = q.add_default_camera().unwrap();
    assert!(matches!(q.set_origin_to_geometry(cam), Err(OpError::NotAMesh(_))));
}
