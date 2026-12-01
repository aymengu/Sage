//! Compare the crease-aware limit patches with a Blender reference:
//! `cargo run --release -p forge-patch --example crease_check -- DIR CASE [MIN_QUADS]`
//! `DIR` holds `CASE.json` (cage + per-edge Blender crease) and `CASE_L6.obj` (or `_L2`; whatever
//! `OBJ` env var names). Blender's subdivided vertices lie on its limit surface, so each one is
//! matched with the nearest point of the patch surface. `MIN_QUADS` refines the cage first (the
//! app refines cages under 100 quads); 0 keeps the raw cage.
use forge_patch::cage::blender_crease_to_sharpness;
use forge_patch::{Cage, limit};
use glam::Vec3;
use std::collections::HashMap;

pub fn load_cage(json: &str) -> Cage {
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    let pos: Vec<Vec3> = v["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            Vec3::new(
                p[0].as_f64().unwrap() as f32,
                p[1].as_f64().unwrap() as f32,
                p[2].as_f64().unwrap() as f32,
            )
        })
        .collect();
    let quads: Vec<[u32; 4]> = v["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| std::array::from_fn(|i| f[i].as_u64().unwrap() as u32))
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
                blender_crease_to_sharpness(e["crease"].as_f64().unwrap() as f32),
            )
        })
        .collect();
    Cage::from_quads(pos, quads).unwrap().with_creases(creases)
}

fn parse_obj_positions(text: &str) -> Vec<Vec3> {
    text.lines()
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

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (dir, case) = (&a[1], &a[2]);
    let min_quads: usize = a.get(3).map_or(0, |s| s.parse().unwrap());
    let obj = std::env::var("OBJ").unwrap_or_else(|_| "L6".into());
    let cage = load_cage(&std::fs::read_to_string(format!("{dir}/{case}.json")).unwrap());
    let cage = cage.refine_to(min_quads).unwrap();
    let reference =
        parse_obj_positions(&std::fs::read_to_string(format!("{dir}/{case}_{obj}.obj")).unwrap());
    let patches = limit::build(&cage).expect("within budget");

    // Sample every patch densely and hash the samples into a grid.
    let n = 48usize;
    let mut samples: Vec<Vec3> = Vec::with_capacity(patches.len() * (n + 1) * (n + 1));
    for p in &patches {
        for i in 0..=n {
            for j in 0..=n {
                samples.push(limit::eval(p, i as f32 / n as f32, j as f32 / n as f32));
            }
        }
    }
    let cell = 0.02f32;
    let key = |p: Vec3| {
        (
            (p.x / cell).floor() as i32,
            (p.y / cell).floor() as i32,
            (p.z / cell).floor() as i32,
        )
    };
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for (i, &s) in samples.iter().enumerate() {
        grid.entry(key(s)).or_default().push(i as u32);
    }
    let mut d: Vec<f32> = reference
        .iter()
        .map(|&r| {
            let (cx, cy, cz) = key(r);
            let mut best = f32::MAX;
            for rad in 1..=6 {
                for dx in -rad..=rad {
                    for dy in -rad..=rad {
                        for dz in -rad..=rad {
                            if let Some(v) = grid.get(&(cx + dx, cy + dy, cz + dz)) {
                                for &i in v {
                                    best = best.min((samples[i as usize] - r).length());
                                }
                            }
                        }
                    }
                }
                if best < cell * rad as f32 {
                    break;
                }
            }
            best
        })
        .collect();
    d.sort_by(|a, b| a.total_cmp(b));
    let (lo, hi) = cage.bounds();
    let diag = (hi - lo).length();
    let q = |f: f32| d[((d.len() - 1) as f32 * f) as usize];
    println!(
        "{case}: {} cage quads, {} Blender vertices; distance median {:.5}, p99 {:.5}, max {:.5} ({:.3}% of bbox diagonal)",
        cage.quads.len(),
        d.len(),
        q(0.5),
        q(0.99),
        d[d.len() - 1],
        100.0 * d[d.len() - 1] / diag
    );
}
