//! Headless picking and the scene cache (README step 6a (i): the viewport must draw and pick more
//! than one mesh; this is the part of that which needs no window or GPU).

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetKey, SetTransform, SetVisible};
use forge_core::{Project, SceneCache, evaluate_scene, pick_object};

fn put(p: &mut Project, id: forge_core::ObjectId, t: Transform) {
    p.execute("Move", SetTransform { id, transform: t }).unwrap();
}

fn x(v: f32) -> Transform {
    Transform::from_translation(Vec3::new(v, 0.0, 0.0))
}

#[test]
fn a_ray_hits_a_cube_on_its_near_face() {
    let m = Mesh::cube(1.0);
    let h = m.raycast(Vec3::new(-5.0, 0.2, 0.3), Vec3::X).unwrap();
    assert!((h.t - 4.0).abs() < 1e-4, "t = {}", h.t);
    assert!(m.raycast(Vec3::new(-5.0, 2.0, 0.0), Vec3::X).is_none(), "passes beside it");
    assert!(m.raycast(Vec3::new(5.0, 0.0, 0.0), Vec3::X).is_none(), "pointing away");
    assert!(m.raycast(Vec3::ZERO, Vec3::ZERO).is_none(), "zero direction");
    assert!(m.raycast(Vec3::NAN, Vec3::X).is_none());
    let inside = m.raycast(Vec3::ZERO, Vec3::Z).unwrap();
    assert!((inside.t - 1.0).abs() < 1e-4, "inside a closed mesh hits the wall");
    // Not unit length: t is in units of the direction.
    assert!((m.raycast(Vec3::new(-5.0, 0.0, 0.0), Vec3::X * 2.0).unwrap().t - 2.0).abs() < 1e-4);
}

#[test]
fn the_nearest_object_wins_and_t_is_world_space() {
    let mut p = Project::new();
    let far = p.add_mesh_object("Far", Mesh::cube(1.0)).unwrap();
    let near = p.add_mesh_object("Near", Mesh::cube(1.0)).unwrap();
    put(&mut p, far, x(10.0));
    put(&mut p, near, x(4.0));
    let scene = evaluate_scene(p.doc());
    let hit = pick_object(&scene, Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap();
    assert_eq!(hit.object, near);
    assert!((hit.t - 8.0).abs() < 1e-3, "-5 to the near face at 3: {}", hit.t);
    let from_behind = pick_object(&scene, Vec3::new(20.0, 0.0, 0.0), -Vec3::X).unwrap();
    assert_eq!(from_behind.object, far);
}

#[test]
fn scale_rotation_and_parents_are_respected() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let mut t = x(0.0);
    t.scale = Vec3::new(3.0, 1.0, 1.0);
    put(&mut p, a, t);
    let scene = evaluate_scene(p.doc());
    let h = pick_object(&scene, Vec3::new(-10.0, 0.0, 0.0), Vec3::X).unwrap();
    assert!((h.t - 7.0).abs() < 1e-3, "face at x = -3: {}", h.t);

    let mut t = x(0.0);
    t.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
    put(&mut p, a, t);
    let scene = evaluate_scene(p.doc());
    let h = pick_object(&scene, Vec3::new(-10.0, 0.0, 0.0), Vec3::X).unwrap();
    assert!((h.t - (10.0 - 2f32.sqrt())).abs() < 1e-3, "a corner points at us: {}", h.t);

    let child = p.add_mesh_object("Child", Mesh::cube(0.25)).unwrap();
    p.reparent_keeping_world(child, Some(a)).unwrap();
    put(&mut p, child, x(0.0));
    put(&mut p, a, x(50.0));
    let scene = evaluate_scene(p.doc());
    let h = pick_object(&scene, Vec3::new(40.0, 0.0, 0.0), Vec3::X).unwrap();
    assert!(h.object == a || h.object == child);
    assert!((h.t - 9.0).abs() < 1e-3, "follows the parent: {}", h.t);
}

#[test]
fn hidden_objects_cameras_and_flat_objects_are_never_hit() {
    let mut p = Project::new();
    let cam = p.add_default_camera().unwrap();
    let cube = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let ray = (Vec3::new(-5.0, 0.0, 0.0), Vec3::X);
    assert_eq!(pick_object(&evaluate_scene(p.doc()), ray.0, ray.1).unwrap().object, cube);
    p.execute("Hide", SetVisible { id: cube, visible: false }).unwrap();
    assert!(pick_object(&evaluate_scene(p.doc()), ray.0, ray.1).is_none());
    p.execute("Show", SetVisible { id: cube, visible: true }).unwrap();
    let mut flat = x(0.0);
    flat.scale = Vec3::new(0.0, 1.0, 1.0);
    put(&mut p, cube, flat);
    assert!(pick_object(&evaluate_scene(p.doc()), ray.0, ray.1).is_none());
    let _ = cam;
}

#[test]
fn the_cache_rebuilds_only_when_project_revision_or_frame_change() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let mut c = SceneCache::new();
    assert_eq!(c.get(&p, 1).len(), 1);
    assert_eq!(c.get(&p, 1).len(), 1);
    assert_eq!(c.builds(), 1, "idle frames cost nothing");

    c.get(&p, 2);
    assert_eq!(c.builds(), 2, "a new frame is a new evaluation");

    put(&mut p, a, x(1.0));
    c.get(&p, 2);
    assert_eq!(c.builds(), 3, "an edit");
    p.undo();
    c.get(&p, 2);
    assert_eq!(c.builds(), 4, "undo bumps the revision too");

    c.invalidate();
    c.get(&p, 2);
    assert_eq!(c.builds(), 5);

    // A different project with the same revision must not be mistaken for the cached one.
    let q = Project::new();
    assert_eq!(q.revision(), 0);
    assert!(c.get(&q, 2).is_empty());
    assert_eq!(c.builds(), 6);
}

#[test]
fn the_cached_scene_follows_animation_and_matches_direct_evaluation() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.execute("K", SetKey { id: a, frame: 1, value: Some(Vec3::ZERO) }).unwrap();
    p.execute("K", SetKey { id: a, frame: 11, value: Some(Vec3::new(10.0, 0.0, 0.0)) }).unwrap();
    let mut c = SceneCache::new();
    let w6 = c.get(&p, 6)[0].world;
    assert!((w6.w_axis.x - 5.0).abs() < 1e-4);
    assert_eq!(w6, forge_core::evaluate_scene_at(p.doc(), 6)[0].world);
}
