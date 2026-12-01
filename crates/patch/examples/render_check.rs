//! Renders a refined cube cage with the patch pipeline and writes `patch_check.ppm`
//! (a quick visual check that works headless): `cargo run -p forge-patch --example render_check`.
use forge_patch::{Cage, PatchParams, PatchRenderer, PatchView};
use glam::{Vec3, vec3};

fn main() {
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
    let cage = Cage::from_quads(pos, quads).unwrap().refine_to(24).unwrap();
    let mut r = PatchRenderer::new().expect("GPU adapter");
    let gc = r.upload(&cage).unwrap();
    let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
    let mut f = r.render(&gc, &view, &PatchParams::default(), 480, 360);
    for _ in 0..3 {
        f = r.render(&gc, &view, &PatchParams::default(), 480, 360);
    }
    println!("stats: {:?}", f.stats);
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    for px in f.rgba.chunks(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write("patch_check.ppm", out).unwrap();
}
