//! Scene bounds and object box select (README step 6a (i), headless half).

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::{Quat, Vec3};
use forge_core::ops::{SetTransform, SetVisible};
use forge_core::{ObjectId, Project, evaluate_scene, objects_in_rect, scene_bounds};

fn put(p: &mut Project, id: ObjectId, t: Transform) {
    p.execute("Move", SetTransform { id, transform: t }).unwrap();
}

fn at(x: f32) -> Transform {
    Transform::from_translation(Vec3::new(x, 0.0, 0.0))
}

/// Looks down -Z: screen x / y are world x / y, everything is in front.
fn top(p: Vec3) -> Option<[f32; 2]> {
    Some([p.x, p.y])
}

fn two_cubes() -> (Project, ObjectId, ObjectId) {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    put(&mut p, a, at(-5.0));
    put(&mut p, b, at(5.0));
    (p, a, b)
}

#[test]
fn bounds_cover_every_mesh_and_can_be_limited_to_some() {
    let (p, a, b) = two_cubes();
    let scene = evaluate_scene(p.doc());
    let (lo, hi) = scene_bounds(&scene, None).unwrap();
    assert!((lo - Vec3::new(-6.0, -1.0, -1.0)).abs().max_element() < 1e-4, "{lo:?}");
    assert!((hi - Vec3::new(6.0, 1.0, 1.0)).abs().max_element() < 1e-4, "{hi:?}");
    let (lo, hi) = scene_bounds(&scene, Some(&[b])).unwrap();
    assert!((lo.x - 4.0).abs() < 1e-4 && (hi.x - 6.0).abs() < 1e-4);
    assert!(scene_bounds(&scene, Some(&[])).is_none(), "an empty list selects nothing");
    let _ = a;
}

#[test]
fn bounds_follow_scale_rotation_and_parents_exactly() {
    let mut p = Project::new();
    let parent = p.add_mesh_object("P", Mesh::cube(1.0)).unwrap();
    let child = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    put(&mut p, parent, Transform::from_translation(Vec3::new(10.0, 0.0, 0.0)));
    p.execute("Parent", forge_core::ops::SetParent { id: child, parent: Some(parent) }).unwrap();
    put(
        &mut p,
        child,
        Transform { translation: Vec3::new(0.0, 5.0, 0.0), rotation: Quat::from_rotation_z(0.5), scale: Vec3::new(2.0, 1.0, 1.0) },
    );
    let scene = evaluate_scene(p.doc());
    let (lo, hi) = scene_bounds(&scene, Some(&[child])).unwrap();
    // Cube of half-size 1 scaled x2 then rotated 0.5 rad about Z: x half-extent = 2cos + 1sin.
    let hx = 2.0 * 0.5f32.cos() + 0.5f32.sin();
    assert!((lo.x - (10.0 - hx)).abs() < 1e-3 && (hi.x - (10.0 + hx)).abs() < 1e-3, "{lo:?} {hi:?}");
    assert!((lo.y + hi.y - 10.0).abs() < 1e-3, "centred on y = 5 (both ends sum to 10)");
}

#[test]
fn bounds_skip_hidden_objects_cameras_and_lights() {
    let (mut p, a, b) = two_cubes();
    p.add_default_camera().unwrap();
    p.add_default_light().unwrap();
    p.execute("Hide", SetVisible { id: a, visible: false }).unwrap();
    let scene = evaluate_scene(p.doc());
    let (lo, hi) = scene_bounds(&scene, None).unwrap();
    assert!((lo.x - 4.0).abs() < 1e-4 && (hi.x - 6.0).abs() < 1e-4, "only B remains: {lo:?} {hi:?}");
    assert!(scene_bounds(&scene, Some(&[a])).is_none(), "a hidden object is not in the scene");
    let _ = b;
    let mut cams = Project::new();
    cams.add_default_camera().unwrap();
    assert!(scene_bounds(&evaluate_scene(cams.doc()), None).is_none(), "no mesh, no bounds");
}

#[test]
fn a_rectangle_picks_the_objects_with_a_vertex_inside_in_scene_order() {
    let (p, a, b) = two_cubes();
    let scene = evaluate_scene(p.doc());
    assert_eq!(objects_in_rect(&scene, top, [-7.0, -2.0], [-4.0, 2.0]), vec![a]);
    assert_eq!(objects_in_rect(&scene, top, [3.0, 2.0], [7.0, -2.0]), vec![b], "corners in any order");
    assert_eq!(objects_in_rect(&scene, top, [-10.0, -10.0], [10.0, 10.0]), vec![a, b]);
    assert!(objects_in_rect(&scene, top, [-2.0, -2.0], [2.0, 2.0]).is_empty(), "the gap between them");
    // Touching a corner counts (edges are inside); a rectangle strictly inside a face has no vertex.
    assert_eq!(objects_in_rect(&scene, top, [-4.0, 1.0], [-3.0, 2.0]), vec![a]);
    assert!(objects_in_rect(&scene, top, [-5.2, -0.2], [-4.8, 0.2]).is_empty());
}

#[test]
fn unprojectable_hidden_and_non_finite_input_pick_nothing() {
    let (mut p, a, b) = two_cubes();
    let scene = evaluate_scene(p.doc());
    let behind = |w: Vec3| if w.x < 0.0 { None } else { Some([w.x, w.y]) };
    assert_eq!(objects_in_rect(&scene, behind, [-10.0, -10.0], [10.0, 10.0]), vec![b], "A is behind the camera");
    assert!(objects_in_rect(&scene, top, [f32::NAN, 0.0], [1.0, 1.0]).is_empty());
    assert!(objects_in_rect(&scene, |_| Some([f32::NAN, 0.0]), [-10.0, -10.0], [10.0, 10.0]).is_empty());
    p.execute("Hide", SetVisible { id: b, visible: false }).unwrap();
    let scene = evaluate_scene(p.doc());
    assert_eq!(objects_in_rect(&scene, top, [-10.0, -10.0], [10.0, 10.0]), vec![a], "hidden objects are not picked");
}
