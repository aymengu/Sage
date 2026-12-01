//! Euler helpers on `Transform`: they must agree with the app's `rotv` (rotate about X, then Y,
//! then Z) so the prototype's `rot: [f32; 3]` can move into the document without changing the picture.

use forge_core::Transform;
use forge_core::geometry::glam::Vec3;

/// The app's `rotv` (`crates/app/src/math.rs`), copied here so the convention is pinned by a test.
fn rotv(a: [f32; 3], r: [f32; 3]) -> [f32; 3] {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = (r[0].cos(), r[0].sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    let (cs, sn) = (r[1].cos(), r[1].sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = (r[2].cos(), r[2].sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    [x, y, z]
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).abs().max_element() < 1e-4
}

#[test]
fn euler_rotation_matches_the_apps_rotv() {
    let cases = [[0.3, -0.7, 1.1], [1.2, 0.4, -2.0], [0.0, 0.0, 0.5], [-0.9, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let points = [[1.0, 0.0, 0.0], [0.0, 2.0, -1.0], [-0.5, 0.25, 3.0]];
    for r in cases {
        let q = Transform::rotation_from_euler_xyz(Vec3::from(r));
        for p in points {
            let want = Vec3::from(rotv(p, r));
            let got = q * Vec3::from(p);
            assert!(near(got, want), "euler {r:?} on {p:?}: {got:?} != {want:?}");
        }
    }
}

#[test]
fn euler_round_trips_through_the_quaternion() {
    for r in [[0.3, -0.7, 1.1], [1.2, 0.4, -2.0], [0.0, 0.0, 0.0], [-0.9, 0.2, 0.0]] {
        let t = Transform::from_trs_euler(Vec3::new(1.0, 2.0, 3.0), Vec3::from(r), Vec3::ONE);
        let back = Transform::from_trs_euler(t.translation, t.euler_xyz(), t.scale);
        // Angles are not unique: compare the rotation they make.
        for p in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, -2.0, 0.5)] {
            assert!(near(t.rotation * p, back.rotation * p), "{r:?}");
        }
        assert!(near(t.euler_xyz(), Vec3::from(r)), "small angles come back as given: {r:?}");
    }
}

#[test]
fn identity_has_zero_euler_angles() {
    assert!(near(Transform::IDENTITY.euler_xyz(), Vec3::ZERO));
    assert!(near(Transform::from_trs_euler(Vec3::ZERO, Vec3::ZERO, Vec3::ONE).matrix().x_axis.truncate(), Vec3::X));
}
