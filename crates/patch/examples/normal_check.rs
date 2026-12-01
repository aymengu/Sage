//! Checks the limit tangent-plane masks against a deep refinement of a perturbed cube.
use forge_patch::Cage;
use forge_patch::limit;
use glam::vec3;
fn main() {
    let mut pos = vec![
        vec3(-1.0, -1.0, -1.0),
        vec3(1.0, -1.0, -1.0),
        vec3(1.0, 1.0, -1.0),
        vec3(-1.0, 1.0, -1.0),
        vec3(-1.0, -1.0, 1.0),
        vec3(1.0, -1.0, 1.0),
        vec3(1.0, 1.0, 1.0),
        vec3(-1.0, 1.0, 1.0),
    ];
    for (i, p) in pos.iter_mut().enumerate() {
        *p += vec3(
            (i as f32 * 1.7).sin(),
            (i as f32 * 2.3).cos(),
            (i as f32 * 0.9).sin(),
        ) * 0.35;
    }
    let quads = vec![
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [1, 2, 6, 5],
        [0, 4, 7, 3],
    ];
    let cage = Cage::from_quads(pos, quads).unwrap();
    let mut deep = cage.clone();
    for _ in 0..7 {
        deep = deep.refine().unwrap();
    }
    let lim = limit::limit_positions(&deep.pos, &deep.quads);
    let dn = limit::limit_normals_ring(&deep.pos, &deep.quads, &lim);
    let ex = limit::limit_normals(&cage.pos, &cage.quads);
    for v in 0..8 {
        println!(
            "v{v}: {:.4} deg",
            ex[v]
                .unwrap()
                .dot(dn[v].unwrap())
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees()
        );
    }
}
