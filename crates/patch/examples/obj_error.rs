//! Fit error of the limit patches on an OBJ cage: `cargo run --release -p forge-patch --example obj_error -- model.obj`.
use forge_geometry::obj::parse_obj;
use forge_patch::{limit, Cage};
use std::collections::HashSet;

fn main() {
    let text = std::fs::read_to_string(std::env::args().nth(1).expect("obj path")).unwrap();
    let mesh = parse_obj(&text).unwrap();
    let cage = Cage::from_mesh(&mesh).unwrap();
    let t = std::time::Instant::now();
    let patches = limit::build(&cage).expect("within budget");
    println!("{} cage quads, built in {:?}", cage.quads.len(), t.elapsed());
    let err = limit::reference_error(&cage, &patches, 6.min(7));
    let mut nb: Vec<HashSet<u32>> = vec![HashSet::new(); cage.pos.len()];
    for q in &cage.quads {
        for j in 0..4 {
            nb[q[j] as usize].insert(q[(j + 1) % 4]);
            nb[q[j] as usize].insert(q[(j + 3) % 4]);
        }
    }
    let (lo, hi) = cage.bounds();
    let diag = (hi - lo).length();
    let irregular = |f: usize| cage.quads[f].iter().any(|&v| nb[v as usize].len() != 4);
    let stat = |name: &str, sel: &dyn Fn(usize) -> bool| {
        let v: Vec<f32> = (0..err.len()).filter(|&f| sel(f)).map(|f| err[f]).collect();
        if v.is_empty() { return; }
        let max = v.iter().cloned().fold(0.0, f32::max);
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        println!("{name:>22}: {:>5} patches, mean {:.2e}, max {:.2e} ({:.4}% of bbox diagonal)", v.len(), mean, max, 100.0 * max / diag);
    };
    stat("regular patches", &|f| !irregular(f));
    stat("touch an extraordinary", &irregular);
    stat("all", &|_| true);
}
