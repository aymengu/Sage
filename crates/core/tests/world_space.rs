//! Moving and turning a child in WORLD space (README What next 0): the helpers the app's G / R use.

use forge_core::Transform;
use forge_core::geometry::glam::{Mat4, Quat, Vec3};

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

/// The same rotation (q and -q are one rotation; `angle_between` loses precision near 0).
fn same_rot(a: Quat, b: Quat) -> bool {
    a.dot(b).abs() > 1.0 - 1e-6
}

/// A parent turned 90 degrees about Z, moved to (5, 0, 0), scaled 2.
fn parent() -> Mat4 {
    Transform { translation: Vec3::new(5.0, 0.0, 0.0), rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), scale: Vec3::splat(2.0) }.matrix()
}

#[test]
fn a_world_step_becomes_the_matching_step_in_the_parent_space() {
    let p = parent();
    let w = Vec3::new(0.0, 4.0, 0.0); // world +Y
    let local = Transform::world_dir_to_parent(Some(p), w);
    // The parent's local X axis points along world Y and is 2 long, so 4 along world Y is 2 along local X.
    assert!(close(local, Vec3::new(2.0, 0.0, 0.0)), "{local:?}");
    // Applying it again through the parent lands on the same world step.
    assert!(close(p.transform_vector3(local), w));
    // No parent: nothing changes.
    assert_eq!(Transform::world_dir_to_parent(None, w), w);
    assert_eq!(Transform::world_point_to_parent(None, w), w);
}

#[test]
fn a_world_point_round_trips_through_the_parent() {
    let p = parent();
    let world = Vec3::new(1.0, 2.0, 3.0);
    let local = Transform::world_point_to_parent(Some(p), world);
    assert!(close(p.transform_point3(local), world));
}

#[test]
fn a_child_turns_about_the_world_axis_not_its_own() {
    let p = parent();
    let child = Transform::from_translation(Vec3::new(1.0, 0.0, 0.0));
    // Turn 90 degrees about world X.
    let after = child.rotated_in_world(Some(p), Vec3::X, std::f32::consts::FRAC_PI_2);
    let world_before = (p * child.matrix()).to_scale_rotation_translation().1;
    let world_after = (p * after.matrix()).to_scale_rotation_translation().1;
    let expect = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * world_before;
    assert!(same_rot(world_after, expect), "world rotation is the old one turned about world X");
    assert_eq!(after.translation, child.translation, "position and scale are kept");
    assert_eq!(after.scale, child.scale);
}

#[test]
fn without_a_parent_it_is_a_plain_turn_about_the_axis() {
    let t = Transform::from_trs_euler(Vec3::ZERO, Vec3::new(0.3, 0.0, 0.0), Vec3::ONE);
    let after = t.rotated_in_world(None, Vec3::Z, 0.5);
    let expect = Quat::from_rotation_z(0.5) * t.rotation;
    assert!(same_rot(after.rotation, expect));
}

#[test]
fn a_degenerate_parent_does_not_poison_the_rotation() {
    let flat = Mat4::from_scale(Vec3::new(0.0, 1.0, 1.0));
    let after = Transform::IDENTITY.rotated_in_world(Some(flat), Vec3::Z, 1.0);
    assert!(after.rotation.is_finite());
}
