//! Edit Mode Shift+D: time of `EditMesh::duplicate` (and of one `EditMesh::clone`, which the app does around it)
//! on a cube sphere of N polygons, with all faces picked and with 1 % of them picked.
//! `cargo run --release -p forge-geometry --example dup_bench -- 100000 500000 1000000`
use forge_geometry::{EditMesh, Selection};
use std::time::Instant;

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let sizes = if sizes.is_empty() { vec![100_000, 500_000, 1_000_000] } else { sizes };
    for want in sizes {
        let n = ((want as f64 / 6.0).sqrt().round() as usize).max(1);
        let (pos, faces) = forge_geometry::bench_scene::cube_sphere(n);
        let m = EditMesh { pos, faces, ..Default::default() };
        let t = Instant::now();
        let c = m.clone();
        let clone_ms = t.elapsed().as_secs_f64() * 1e3;
        drop(c);
        for (label, step) in [("all", 1usize), ("1%", 100)] {
            let mut sel = Selection::none(m.pos.len());
            sel.faces = (0..m.faces.len()).step_by(step).collect();
            let mut w = m.clone();
            let t = Instant::now();
            let (np, nf) = w.duplicate(&sel).unwrap();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            let picked = Selection::from_faces(&w, &nf);
            let sel_ms = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            let _c = picked.clone();
            let selclone_ms = t.elapsed().as_secs_f64() * 1e3;
            let _ = np;
            println!("{:>8} faces  pick {label:>3}: duplicate {ms:8.2} ms (faces {}), one mesh clone {clone_ms:7.2} ms | Selection::from_faces {sel_ms:8.2} ms, clone of it {selclone_ms:7.2} ms", m.faces.len(), nf.len());
        }
    }
}
