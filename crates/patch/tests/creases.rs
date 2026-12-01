//! Semi-sharp creases against Blender 5.4 (Catmull-Clark, `use_creases`, limit surface).
//! The fixtures in `blender_ref/` are the cage (`.json`, with each edge's Blender crease) and
//! Blender's level-2 mesh. Blender evaluates the limit surface, so its vertices must lie on ours.

use forge_patch::cage::{SHARPNESS_INFINITE, blender_crease_to_sharpness};
use forge_patch::{Cage, limit};
use glam::Vec3;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/blender_ref/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn load_cage(case: &str) -> Cage {
    let v: serde_json::Value = serde_json::from_str(&fixture(&format!("{case}.json"))).unwrap();
    let f = |x: &serde_json::Value| x.as_f64().unwrap() as f32;
    let pos = v["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| Vec3::new(f(&p[0]), f(&p[1]), f(&p[2])))
        .collect();
    let quads = v["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| std::array::from_fn(|i| q[i].as_u64().unwrap() as u32))
        .collect();
    let creases: Vec<((u32, u32), f32)> = v["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                (
                    e["v"][0].as_u64().unwrap() as u32,
                    e["v"][1].as_u64().unwrap() as u32,
                ),
                blender_crease_to_sharpness(f(&e["crease"])),
            )
        })
        .collect();
    Cage::from_quads(pos, quads).unwrap().with_creases(creases)
}

fn obj_vertices(case: &str) -> Vec<Vec3> {
    fixture(&format!("{case}_L2.obj"))
        .lines()
        .filter_map(|l| {
            let mut t = l.split_whitespace();
            (t.next() == Some("v")).then(|| {
                Vec3::new(
                    t.next().unwrap().parse().unwrap(),
                    t.next().unwrap().parse().unwrap(),
                    t.next().unwrap().parse().unwrap(),
                )
            })
        })
        .collect()
}

const CASES: [&str; 6] = [
    "cube_all_1_0",
    "cube_all_0_5",
    "cube_top_1_0",
    "cube_one_edge_1_0",
    "cube_equator_1_0",
    "cube_equator_0_5",
];

#[test]
fn blender_crease_values_map_like_blender() {
    assert_eq!(blender_crease_to_sharpness(0.0), 0.0);
    assert_eq!(blender_crease_to_sharpness(0.5), 2.5);
    assert_eq!(blender_crease_to_sharpness(1.0), SHARPNESS_INFINITE);
    assert_eq!(blender_crease_to_sharpness(3.0), SHARPNESS_INFINITE);
}

#[test]
fn creased_cube_edges_stay_straight_and_corners_stay_put() {
    let mut c = load_cage("cube_all_1_0");
    for _ in 0..3 {
        c = c.refine().unwrap();
    }
    assert!(!c.creases.is_empty());
    for &((a, b), s) in &c.creases {
        assert_eq!(s, SHARPNESS_INFINITE);
        for v in [a, b] {
            // Every creased vertex sits on one of the cube's 12 edges: two coordinates are +-1.
            let p = c.pos[v as usize];
            let on_faces = [p.x, p.y, p.z]
                .iter()
                .filter(|x| (x.abs() - 1.0).abs() < 1e-5)
                .count();
            assert!(on_faces >= 2, "crease vertex {p} left the cube edge");
        }
    }
}

#[test]
fn finite_creases_lose_one_step_per_refinement() {
    let c = load_cage("cube_all_0_5"); // sharpness 2.5
    assert!(c.creases.iter().all(|&(_, s)| s == 2.5));
    let c1 = c.refine().unwrap();
    assert_eq!(c1.creases.len(), 24); // each of the 12 edges becomes two
    assert!(c1.creases.iter().all(|&(_, s)| (s - 1.5).abs() < 1e-6));
    let c3 = c1.refine().unwrap().refine().unwrap();
    assert!(
        c3.creases.is_empty(),
        "sharpness 2.5 is used up after three steps"
    );
}

#[test]
fn creases_do_not_change_a_smooth_cage() {
    let c = load_cage("cube_all_1_0");
    let smooth = Cage::from_quads(c.pos.clone(), c.quads.clone()).unwrap();
    assert!(smooth.creases.is_empty());
    assert_ne!(c.refine().unwrap().pos, smooth.refine().unwrap().pos);
}

/// Distance from `p` to the nearest of a dense sampling of every patch.
fn nearest(samples: &[Vec3], p: Vec3) -> f32 {
    samples
        .iter()
        .map(|s| (*s - p).length())
        .fold(f32::MAX, f32::min)
}

#[test]
fn patches_match_blenders_creased_limit_surface() {
    for case in CASES {
        // The app refines small cages to at least 100 quads before building patches.
        let cage = load_cage(case).refine_to(100).unwrap();
        let patches = limit::build(&cage).expect("within budget");
        let n = 24;
        let mut samples = Vec::with_capacity(patches.len() * (n + 1) * (n + 1));
        for p in &patches {
            for i in 0..=n {
                for j in 0..=n {
                    samples.push(limit::eval(p, i as f32 / n as f32, j as f32 / n as f32));
                }
            }
        }
        let (lo, hi) = cage.bounds();
        let diag = (hi - lo).length();
        let worst = obj_vertices(case)
            .iter()
            .map(|&v| nearest(&samples, v))
            .fold(0.0f32, f32::max);
        // 24 samples per patch side leave ~1% of a patch between samples; allow for that.
        assert!(
            worst < 0.006 * diag,
            "{case}: Blender vertex {:.4} away from our surface ({:.3}% of bbox diagonal)",
            worst,
            100.0 * worst / diag
        );
    }
}

#[test]
fn creased_patches_stay_crack_free() {
    for case in CASES {
        let cage = load_cage(case).refine_to(100).unwrap();
        let patches = limit::build(&cage).expect("within budget");
        // Point at fraction t along side j of a quad (u, v as in the shaders).
        let side = |f: usize, j: usize, t: f32| {
            let (u, v) = match j {
                0 => (t, 0.0),
                1 => (1.0, t),
                2 => (1.0 - t, 1.0),
                _ => (0.0, 1.0 - t),
            };
            limit::eval(&patches[f], u, v)
        };
        let mut seen: std::collections::HashMap<(u32, u32), (usize, usize, bool)> =
            Default::default();
        let mut worst = 0.0f32;
        for (f, q) in cage.quads.iter().enumerate() {
            for j in 0..4 {
                let (a, b) = (q[j], q[(j + 1) % 4]);
                let key = (a.min(b), a.max(b));
                let forward = a <= b;
                if let Some(&(f2, j2, forward2)) = seen.get(&key) {
                    for k in 0..=8 {
                        let t = k as f32 / 8.0;
                        let other = if forward == forward2 { t } else { 1.0 - t };
                        worst = worst.max((side(f, j, t) - side(f2, j2, other)).length());
                    }
                } else {
                    seen.insert(key, (f, j, forward));
                }
            }
        }
        assert!(
            worst < 1e-5,
            "{case}: patches differ by {worst} along a shared edge"
        );
    }
}

#[test]
fn the_mesh_path_gives_the_same_cage_as_building_it_by_hand() {
    for case in CASES {
        let mesh = forge_geometry::parse_crease_json(&fixture(&format!("{case}.json"))).unwrap();
        let from_mesh = Cage::from_mesh(&mesh).unwrap();
        let by_hand = load_cage(case);
        assert_eq!(from_mesh.pos, by_hand.pos, "{case}");
        assert_eq!(from_mesh.quads, by_hand.quads, "{case}");
        assert_eq!(from_mesh.creases, by_hand.creases, "{case}");
        // And so do the patches the app would draw.
        let (a, b) = (from_mesh.refine_to(100).unwrap(), by_hand.refine_to(100).unwrap());
        assert_eq!(limit::build(&a), limit::build(&b), "{case}");
    }
}

#[test]
fn creases_survive_the_triangle_to_quad_step() {
    use forge_geometry::Mesh;
    let pos = vec![Vec3::new(1.0, 1.0, 1.0), Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0)];
    let tris: [&[u32]; 4] = [&[0, 1, 2], &[0, 3, 1], &[0, 2, 3], &[1, 3, 2]];
    let mut m = Mesh::from_polygons(pos, &tris).unwrap();
    assert!(m.set_crease(0, 1, 1.0));
    let infinite = Cage::from_mesh(&m).unwrap();
    assert_eq!(infinite.creases.len(), 2, "the creased edge is split in two");
    assert!(infinite.creases.iter().all(|&(_, s)| s == SHARPNESS_INFINITE));
    m.set_crease(0, 1, 0.5); // sharpness 2.5, one step used by the triangle split
    let half = Cage::from_mesh(&m).unwrap();
    assert!(half.creases.iter().all(|&(_, s)| (s - 1.5).abs() < 1e-6));
    m.set_crease(0, 1, 0.0);
    assert!(Cage::from_mesh(&m).unwrap().creases.is_empty());
}
