//! Proportional editing (O + G in Edit Mode) on a cube sphere of N polygons with 1 % and all of the points picked:
//! the one-off weights (`proportional_weights`) and what one mouse event then costs. The old rule looked every
//! unpicked point up against every picked one on EVERY event (the brute-force column, only run on small sizes).
//! `cargo run --release -p forge-geometry --example prop_bench -- 10000 100000 1000000`
use std::time::Instant;

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let sizes = if sizes.is_empty() { vec![10_000, 100_000, 1_000_000] } else { sizes };
    for want in sizes {
        let n = ((want as f64 / 6.0).sqrt().round() as usize).max(1);
        let (pos, faces) = forge_geometry::bench_scene::cube_sphere(n);
        for (label, every) in [("1%", 100usize), ("10%", 10)] {
            let picked: Vec<usize> = (0..pos.len()).step_by(every).collect();
            let t = Instant::now();
            let w = forge_geometry::proportional_weights(&pos, &picked, 0.3);
            let weights_ms = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            let mut cur = pos.clone();
            let l = [0.01, 0.0, 0.0];
            for (k, wt) in &w {
                cur[*k] = [pos[*k][0] + l[0] * wt, pos[*k][1] + l[1] * wt, pos[*k][2] + l[2] * wt];
            }
            let event_ms = t.elapsed().as_secs_f64() * 1e3;
            let brute = if pos.len() * picked.len() < 400_000_000 {
                let t = Instant::now();
                let mut s = 0.0f32;
                for k in 0..pos.len() {
                    let mut dmin = f32::MAX;
                    for p in &picked {
                        let e = [pos[k][0] - pos[*p][0], pos[k][1] - pos[*p][1], pos[k][2] - pos[*p][2]];
                        dmin = dmin.min((e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt());
                    }
                    s += dmin;
                }
                std::hint::black_box(s);
                format!("{:9.1} ms per event", t.elapsed().as_secs_f64() * 1e3)
            } else {
                "too slow to run (> 4e8 steps per event)".to_string()
            };
            println!("{:>8} faces / {:>8} points, {label:>3} picked: weights once {weights_ms:8.2} ms | one event {event_ms:7.3} ms ({} points follow) | old rule: {brute}", faces.len(), pos.len(), w.len());
        }
    }
}
