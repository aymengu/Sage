//! Replica of the app's per-point object transform (`Blender::cube_t` = `slot_xf` + `SlotXf::apply`) against the batched
//! form (`cube_world` / `SlotXf::apply_all`): the pose is resolved from the document once instead of once per point.
//! `cargo run --release -p forge-core --example xform_bench`
use forge_core::geometry::Mesh;
use forge_core::Project;
use std::time::Instant;

type V3 = [f32; 3];
fn rotv(a: V3, r: V3) -> V3 {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = (r[0].cos(), r[0].sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    let (cs, sn) = (r[1].cos(), r[1].sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = (r[2].cos(), r[2].sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    [x, y, z]
}

fn main() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let doc = p.doc();
    let pts: Vec<V3> = (0..1_000_000).map(|i| [i as f32 * 1e-6, (i % 977) as f32 * 1e-3, (i % 13) as f32]).collect();
    let per_point = |a: V3| -> V3 {
        // slot_xf: pose lookup, parent matrix, euler from the quaternion, every call
        let t = doc.pose_at(id, 1).unwrap_or_default();
        let par = doc.object(id).and_then(|o| o.parent).and_then(|q| doc.world_matrix_at(q, 1));
        let (scl, rot, pos) = (t.scale.to_array(), t.euler_xyz().to_array(), t.translation.to_array());
        let s = [a[0] * scl[0], a[1] * scl[1], a[2] * scl[2]];
        let r = rotv(s, rot);
        let q = [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2]];
        match par {
            Some(m) => m.transform_point3(q.into()).to_array(),
            None => q,
        }
    };
    let t0 = Instant::now();
    let a: Vec<V3> = pts.iter().map(|q| per_point(*q)).collect();
    let old = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = Instant::now();
    let t = doc.pose_at(id, 1).unwrap_or_default();
    let (scl, rot, pos) = (t.scale.to_array(), t.euler_xyz().to_array(), t.translation.to_array());
    let (c0, c1, c2) = ((rot[0].cos(), rot[0].sin()), (rot[1].cos(), rot[1].sin()), (rot[2].cos(), rot[2].sin()));
    let b: Vec<V3> = pts
        .iter()
        .map(|a| {
            let (x, y, z) = (a[0] * scl[0], a[1] * scl[1], a[2] * scl[2]);
            let (y, z) = (y * c0.0 - z * c0.1, y * c0.1 + z * c0.0);
            let (x, z) = (x * c1.0 + z * c1.1, -x * c1.1 + z * c1.0);
            let (x, y) = (x * c2.0 - y * c2.1, x * c2.1 + y * c2.0);
            [x + pos[0], y + pos[1], z + pos[2]]
        })
        .collect();
    let new = t1.elapsed().as_secs_f64() * 1e3;
    assert_eq!(a, b, "identical numbers");
    println!("1M points: per-point pose lookup {old:.1} ms, batched {new:.1} ms ({:.0}x), results identical", old / new);
}
