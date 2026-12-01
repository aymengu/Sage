//! Times the limit-patch build for a few cage sizes: `cargo run --release -p forge-patch --example limit_bench`.
use forge_geometry::Mesh;
use forge_patch::{limit, Cage};
use std::time::Instant;

fn main() {
    let mut cage = Cage::from_mesh(&Mesh::cube(1.0)).unwrap();
    for _ in 0..8 {
        let n = cage.quads.len();
        let lv = limit::levels_for(n);
        let t = Instant::now();
        let p = limit::build(&cage);
        println!("{n:>8} quads: levels {lv:?}, {} patches in {:?}", p.map_or(0, |p| p.len()), t.elapsed());
        cage = cage.refine().unwrap();
    }
}
