//! Renders an OBJ cage with the patch pipeline: `cargo run --release -p forge-patch --example obj_render -- model.obj out.ppm`.
use forge_geometry::obj::parse_obj;
use forge_patch::{Cage, PatchParams, PatchRenderer, PatchView};
use glam::vec3;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cage = Cage::from_mesh(&parse_obj(&std::fs::read_to_string(&a[0]).unwrap()).unwrap()).unwrap();
    let (lo, hi) = cage.bounds();
    let c = (lo + hi) * 0.5;
    let d = (hi - lo).length();
    let mut r = PatchRenderer::new().expect("GPU adapter");
    let gc = r.upload(&cage).unwrap();
    let mut view = PatchView::looking_at(c + vec3(0.9, -1.1, 0.6).normalize() * d * 1.1, c);
    view.up = glam::Vec3::Z;
    let p = PatchParams { occlusion: false, base_color: [0.75, 0.6, 0.55], ..Default::default() };
    let f = r.render(&gc, &view, &p, 640, 640);
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    for px in f.rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(&a[1], out).unwrap();
}
