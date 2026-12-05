use forge_render::Renderer;
use std::time::Instant;
fn main() {
    let r = Renderer::new().expect("renderer");
    let (mut pos, faces) = forge_geometry::bench_scene::cube_sphere(577); // ~2M faces
    println!("points {} faces {}", pos.len(), faces.len());
    let t = Instant::now();
    let mut g = r.upload_faces(&pos, &faces);
    println!("upload_faces {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    for frac in [0.02f64, 0.10, 0.20, 0.30, 1.0] {
        let n = (pos.len() as f64 * frac) as usize;
        let start = pos.len() / 3;
        for k in 0..3 {
            for p in pos.iter_mut().skip(start).take(n) { p[2] += 0.001 * (k as f32 + 1.0); }
            let t = Instant::now();
            assert!(r.update_points(&mut g, &pos, &faces));
            println!("frac {frac:.2} run {k}: update_points {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        }
    }
}
