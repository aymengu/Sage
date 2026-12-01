//! Normal jump across shared patch edges of the limit surface (degrees), by distance from the
//! nearest corner. `cargo run --release -p forge-patch --example seam_check [refine_steps]`.
use forge_patch::{Cage, limit};
use glam::{Vec3, vec3};
fn side_uv(s: usize, t: f32) -> (f32, f32) {
    [(t, 0.0), (1.0, t), (1.0 - t, 1.0), (0.0, 1.0 - t)][s]
}
fn nrm(p: &limit::PatchCtrl, u: f32, v: f32) -> Vec3 {
    let h = 1e-3;
    let (u, v) = (u.clamp(h, 1.0 - h), v.clamp(h, 1.0 - h));
    let du = limit::eval(p, u + h, v) - limit::eval(p, u - h, v);
    let dv = limit::eval(p, u, v + h) - limit::eval(p, u, v - h);
    du.cross(dv).normalize()
}
fn main() {
    let steps: usize = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(0);
    let pos = vec![
        vec3(-1.0, -1.0, -1.0),
        vec3(1.0, -1.0, -1.0),
        vec3(1.0, 1.0, -1.0),
        vec3(-1.0, 1.0, -1.0),
        vec3(-1.0, -1.0, 1.0),
        vec3(1.0, -1.0, 1.0),
        vec3(1.0, 1.0, 1.0),
        vec3(-1.0, 1.0, 1.0),
    ];
    let quads = vec![
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [1, 2, 6, 5],
        [0, 4, 7, 3],
    ];
    let mut cage = Cage::from_quads(pos, quads).unwrap();
    for _ in 0..steps {
        cage = cage.refine().unwrap();
    }
    let patches = limit::build(&cage).unwrap();
    let mut edges = std::collections::HashMap::new();
    for (f, q) in cage.quads.iter().enumerate() {
        for s in 0..4 {
            edges
                .entry((q[s].min(q[(s + 1) % 4]), q[s].max(q[(s + 1) % 4])))
                .or_insert_with(Vec::new)
                .push((f, s));
        }
    }
    let mut worst = [0.0f32; 4]; // t in [0,.1), [.1,.25), [.25,.5), mid
    for ((_, _), fs) in &edges {
        if fs.len() != 2 {
            continue;
        }
        let ((f, s), (g, r)) = (fs[0], fs[1]);
        let (qf, qg) = (cage.quads[f], cage.quads[g]);
        let same_dir = qf[s] == qg[r];
        for k in 1..20 {
            let t = k as f32 / 20.0;
            let (u, v) = side_uv(s, t);
            let (u2, v2) = side_uv(r, if same_dir { t } else { 1.0 - t });
            let a = nrm(&patches[f], u, v);
            let b = nrm(&patches[g], u2, v2);
            let ang = a.dot(b).abs().clamp(0.0, 1.0).acos().to_degrees();
            let d = t.min(1.0 - t);
            let i = if d < 0.1 {
                0
            } else if d < 0.25 {
                1
            } else {
                2
            };
            worst[i] = worst[i].max(ang);
        }
    }
    println!(
        "refine {steps}: worst normal jump across edges: <0.1 of the edge from a corner {:.2} deg, 0.1-0.25: {:.2}, middle: {:.2}",
        worst[0], worst[1], worst[2]
    );
}
