//! `cargo run -p forge-render --example snapshot` writes snapshot.ppm
use forge_geometry::Mesh;
use forge_render::{Camera, Renderer};
use std::io::Write;

fn main() {
    let r = Renderer::new().expect("GPU adapter");
    let (w, h) = (512u32, 384u32);
    let img = r.render_to_rgba(&Mesh::cube(1.0), &Camera::default(), w, h);
    let mut f = std::fs::File::create("snapshot.ppm").unwrap();
    write!(f, "P6\n{w} {h}\n255\n").unwrap();
    for p in img.chunks(4) {
        f.write_all(&p[..3]).unwrap();
    }
    println!("wrote snapshot.ppm");
}
