//! Renders the raw 6-quad cube cage from a direction given on the command line and writes a PPM:
//! `cargo run -p forge-patch --example angle_check -- -1 0 0 out.ppm [refine]`.
use forge_patch::{Cage, PatchParams, PatchRenderer, PatchView};
use glam::{Vec3, vec3};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let d = vec3(a[0].parse().unwrap(), a[1].parse().unwrap(), a[2].parse().unwrap()).normalize();
    let pos = vec![
        vec3(-1.0, -1.0, -1.0), vec3(1.0, -1.0, -1.0), vec3(1.0, 1.0, -1.0), vec3(-1.0, 1.0, -1.0),
        vec3(-1.0, -1.0, 1.0), vec3(1.0, -1.0, 1.0), vec3(1.0, 1.0, 1.0), vec3(-1.0, 1.0, 1.0),
    ];
    let quads = vec![[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
    let mut cage = Cage::from_quads(pos, quads).unwrap();
    if a.get(4).is_some() {
        cage = cage.refine().unwrap();
    }
    let mut r = PatchRenderer::new().expect("GPU adapter");
    let gc = r.upload(&cage).unwrap();
    let mut view = PatchView::looking_at(d * 3.5, Vec3::ZERO);
    if d.x == 0.0 && d.z == 0.0 { view.up = Vec3::Z; }
    let p = PatchParams { occlusion: false, ..Default::default() };
    let f = r.render(&gc, &view, &p, 256, 256);
    println!("stats: {:?}", f.stats);
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    for px in f.rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(&a[3], out).unwrap();
}
