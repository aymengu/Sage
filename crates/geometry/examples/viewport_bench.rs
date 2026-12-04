//! Headless viewport benchmark: the CPU work Sage does per viewport frame on a dense mesh, measured at several
//! polygon counts. Run (release only, numbers from a debug build mean nothing):
//!
//!   cargo run --release -p forge-geometry --example viewport_bench -- [--sizes 100k,500k,1m,5m,10m] [--reps N] [--out bench/results]
//!
//! There is no GPU here, so GPU %, VRAM and real FPS are reported as `n/a`; `fps` is the CPU pipeline's own upper
//! bound (1000 / frame ms of the stages below). Each stage mirrors what the app does per frame:
//!   key      mesh fingerprint (checked on EVERY frame, cache hit or not)
//!   occlude  project every vertex + draw every face into the CPU depth buffer (rebuilt whenever the view moves)
//!   outline  face normals + front flags + silhouette edges (Object Mode outline, rebuilt with the view)
//!   canvas   the dense overlay image: 60 000 edges + 60 000 points
//! Frames: `hover` = key only (cache hit), `orbit` = key + occlude + outline + canvas (cache miss).

use forge_geometry::canvas::Canvas;
use forge_geometry::fast::{Fp, SilhouetteTopo};
use forge_geometry::raster::DepthBuffer;
use std::time::Instant;

type V3 = [f32; 3];

/// Cube sphere with `n` segments per cube side: 6 n^2 welded quads, wound outward. Vertex ids are computed
/// (no hash map), so building a 10M polygon scene takes seconds.
fn cube_sphere(n: usize) -> (Vec<V3>, Vec<Vec<usize>>) {
    let m = n + 1;
    let row = 2 * m + 2 * (n - 1); // points of one i-slice strictly inside 0 < i < n
    let id = |i: usize, j: usize, k: usize| -> usize {
        if i == 0 {
            j * m + k
        } else if i == n {
            m * m + j * m + k
        } else {
            let base = 2 * m * m + (i - 1) * row;
            if j == 0 {
                base + k
            } else if j == n {
                base + m + k
            } else {
                base + 2 * m + (j - 1) * 2 + (k == n) as usize
            }
        }
    };
    let total = 2 * m * m + (n - 1) * row;
    let mut pos: Vec<V3> = vec![[0.0; 3]; total];
    let c = |a: usize| 2.0 * a as f32 / n as f32 - 1.0;
    for i in 0..m {
        for j in 0..m {
            for k in 0..m {
                if i != 0 && i != n && j != 0 && j != n && k != 0 && k != n {
                    continue;
                }
                let (x, y, z) = (c(i), c(j), c(k));
                let l = (x * x + y * y + z * z).sqrt();
                pos[id(i, j, k)] = [x / l, y / l, z / l];
            }
        }
    }
    let mut faces = Vec::with_capacity(6 * n * n);
    for axis in 0..3 {
        for side in 0..2 {
            let fixed = side * n;
            for a in 0..n {
                for b in 0..n {
                    let at = |u: usize, v: usize| match axis {
                        0 => id(fixed, u, v),
                        1 => id(u, fixed, v),
                        _ => id(u, v, fixed),
                    };
                    let mut f = vec![at(a, b), at(a + 1, b), at(a + 1, b + 1), at(a, b + 1)];
                    let (p0, p1, p2) = (pos[f[0]], pos[f[1]], pos[f[2]]);
                    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                    let e2 = [p2[0] - p1[0], p2[1] - p1[1], p2[2] - p1[2]];
                    let nrm = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    if nrm[0] * p0[0] + nrm[1] * p0[1] + nrm[2] * p0[2] < 0.0 {
                        f.reverse();
                    }
                    faces.push(f);
                }
            }
        }
    }
    (pos, faces)
}

/// A perspective camera, the same maths as the app's `Proj`.
struct Cam {
    e: V3,
    r: V3,
    u: V3,
    f: V3,
    fp: f32,
    cx: f32,
    cy: f32,
}
const NR: f32 = 0.05;
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
impl Cam {
    fn orbit(yaw: f32, pitch: f32, dist: f32, w: f32, h: f32) -> Cam {
        let f = [-(yaw.cos() * pitch.cos()), -(yaw.sin() * pitch.cos()), -pitch.sin()];
        let e = [-f[0] * dist, -f[1] * dist, -f[2] * dist];
        let mut r = [f[1] * 1.0 - f[2] * 0.0, f[2] * 0.0 - f[0] * 1.0, 0.0];
        let l = (r[0] * r[0] + r[1] * r[1]).sqrt();
        r = [r[0] / l, r[1] / l, 0.0];
        let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
        Cam { e, r, u, f, fp: h * 1.3, cx: w / 2.0, cy: h / 2.0 }
    }
    fn q(&self, p: V3) -> V3 {
        let d = [p[0] - self.e[0], p[1] - self.e[1], p[2] - self.e[2]];
        [dot(d, self.r), dot(d, self.u), dot(d, self.f)]
    }
    fn s(&self, q: V3) -> [f32; 2] {
        [self.cx + q[0] / q[2] * self.fp, self.cy - q[1] / q[2] * self.fp]
    }
}

/// Reference copy of the app's `occlude::fill_faces` (perspective only).
fn fill_faces(buf: &mut DepthBuffer, cam: &Cam, verts: &[V3], faces: &[Vec<usize>]) {
    let mut qs: Vec<V3> = Vec::with_capacity(8);
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(8);
    let mut ns: Vec<f32> = Vec::with_capacity(8);
    for f in faces {
        if f.len() < 3 || f.iter().any(|k| *k >= verts.len()) {
            continue;
        }
        qs.clear();
        qs.extend(f.iter().map(|k| cam.q(verts[*k])));
        if !qs.iter().all(|q| q[2] > NR) {
            continue;
        }
        pts.clear();
        pts.extend(qs.iter().map(|q| cam.s(*q)));
        ns.clear();
        ns.extend(qs.iter().map(|q| 1.0 / q[2]));
        let corner = |i: usize| [pts[i][0], pts[i][1], ns[i]];
        for i in 1..pts.len() - 1 {
            buf.triangle(corner(0), corner(i), corner(i + 1));
        }
    }
}

fn occlude(cam: &Cam, pos: &[V3], faces: &[Vec<usize>], w: f32, h: f32) -> DepthBuffer {
    let mut buf = DepthBuffer::new(0.0, 0.0, w, h, (w.max(h) / 900.0).max(1.0));
    if std::env::var("REF_FILL").is_ok() {
        fill_faces(&mut buf, cam, pos, faces);
        return buf;
    }
    // what the app does now: project each vertex once, then fill (threaded above 20 000 faces)
    let sv: Vec<V3> = pos
        .iter()
        .map(|p| {
            let q = cam.q(*p);
            if q[2] > NR {
                let s = cam.s(q);
                [s[0], s[1], 1.0 / q[2]]
            } else {
                [f32::NAN, 0.0, 0.0]
            }
        })
        .collect();
    let tf = std::env::var("SUB").is_ok().then(Instant::now);
    forge_geometry::raster::fill_projected(&mut buf, &sv, faces);
    if let Some(t) = tf { eprintln!("  occlude: fill_projected {:.1}ms", t.elapsed().as_secs_f64() * 1e3); }
    buf
}

fn outline(cam: &Cam, pos: &[V3], faces: &[Vec<usize>], topo: &SilhouetteTopo, buf: &DepthBuffer) -> usize {
    let tt = std::env::var("SUB").is_ok().then(Instant::now);
    // REF_FRONT=1 = the old per-frame normals + centroid gather (same flags); default = cached frame data.
    let eye = forge_geometry::normals::Eye::Point(cam.e);
    // OUTLINE=old / new: time the whole app path (normals + adjacency, fingerprints included) as the app calls it.
    if let Ok(mode) = std::env::var("OUTLINE") {
        let t = Instant::now();
        let edges = if mode == "old" {
            let front = forge_geometry::normals::front_flags_cached(pos, faces, eye);
            forge_geometry::fast::silhouette_edges_cached(faces, &front, pos.len())
        } else {
            forge_geometry::normals::outline_edges_cached(pos, faces, eye)
        };
        if std::env::var("SUB").is_ok() { eprintln!("  outline_full {:.1}ms ({} edges)", t.elapsed().as_secs_f64()*1e3, edges.len()); }
        return edges.len();
    }
    let front: Vec<bool> = if std::env::var("REF_FRONT").is_ok() {
        forge_geometry::normals::front_flags(pos, faces, eye)
    } else {
        forge_geometry::normals::front_flags_cached(pos, faces, eye)
    };
    if let Some(t) = tt { eprintln!("  normals+front {:.1}ms", t.elapsed().as_secs_f64()*1e3); }
    let t2 = Instant::now();
    let edges = topo.edges(&front);
    if tt.is_some() { eprintln!("  silhouette_edges {:.1}ms ({} edges)", t2.elapsed().as_secs_f64()*1e3, edges.len()); }
    let t3 = Instant::now();
    // visibility sampling like `Occluder::segments_into` (one sample per 2 px)
    let mut kept = 0usize;
    for (a, b) in &edges {
        let (qa, qb) = (cam.q(pos[*a]), cam.q(pos[*b]));
        if qa[2] < NR || qb[2] < NR {
            continue;
        }
        let (sa, sb) = (cam.s(qa), cam.s(qb));
        let (na, nb) = (1.0 / qa[2], 1.0 / qb[2]);
        let len = (sb[0] - sa[0]).hypot(sb[1] - sa[1]);
        let steps = ((len / 2.0).ceil() as usize).clamp(1, 600);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let n = na + (nb - na) * t;
            if buf.visible(sa[0] + (sb[0] - sa[0]) * t, sa[1] + (sb[1] - sa[1]) * t, n, n.abs() * 0.004 + 1e-6) {
                kept += 1;
            }
        }
    }
    if tt.is_some() { eprintln!("  sampling {:.1}ms", t3.elapsed().as_secs_f64()*1e3); }
    kept
}

fn canvas_pass(w: u32, h: u32) -> u8 {
    let mut c = Canvas::new(w, h);
    let mut s = 0x1234_5678_u32;
    let mut rnd = || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 8) as f32 / (1u32 << 24) as f32
    };
    let tl = Instant::now();
    for _ in 0..60_000 {
        let (x, y) = (rnd() * w as f32, rnd() * h as f32);
        c.line([x, y], [x + rnd() * 12.0 - 6.0, y + rnd() * 12.0 - 6.0], 1.0, [255, 160, 40]);
    }
    let lines_ms = tl.elapsed().as_secs_f64() * 1e3;
    let td = Instant::now();
    let plain = std::env::var("REF_DISC").is_ok();
    for _ in 0..60_000 {
        let p = [rnd() * w as f32, rnd() * h as f32];
        if plain { c.disc_plain(p, 2.5, [255, 255, 255]) } else { c.disc(p, 2.5, [255, 255, 255]) }
    }
    if std::env::var("SUB").is_ok() { eprintln!("  canvas: 60k lines {lines_ms:.1}ms, 60k discs {:.1}ms", td.elapsed().as_secs_f64() * 1e3); }
    c.px[c.px.len() / 2]
}

fn key(pos: &[V3], faces: &[Vec<usize>]) -> u64 {
    Fp::new().points(pos).faces(faces).finish()
}

fn proc_kib(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(field)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}
fn cpu_secs() -> f64 {
    // utime + stime of this process, in seconds (clock ticks of 100 Hz)
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit(')').next()?.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
        })
        .unwrap_or(0.0)
}

struct Stat {
    mean: f64,
    min: f64,
    low1: f64,
}
fn time<T>(reps: usize, mut f: impl FnMut() -> T) -> Stat {
    std::hint::black_box(f());
    let mut v: Vec<f64> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(f());
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let p99 = v[((v.len() as f64 * 0.99).ceil() as usize).clamp(1, v.len()) - 1];
    Stat { mean, min: v[0], low1: p99 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let sizes = arg("--sizes").unwrap_or_else(|| "100k,500k,1m,5m,10m".into());
    let reps_opt: Option<usize> = arg("--reps").and_then(|r| r.parse().ok());
    let out_dir = arg("--out");
    let (w, h) = (1600.0_f32, 900.0_f32);
    let mut rows: Vec<String> = vec![];
    println!("Sage viewport CPU benchmark  (viewport {w}x{h}, no GPU: gpu% / vram / true FPS = n/a)");
    println!("{:>7} {:>9} {:>6} | {:>8} {:>9} {:>9} {:>9} | {:>9} {:>8} {:>8} {:>6} {:>6} | {:>8} {:>8}",
        "target", "polygons", "objs", "key ms", "occlude", "outline", "canvas", "orbit ms", "fps", "1%low", "hover", "cpu%", "rss MiB", "bench s");
    for s in sizes.split(',') {
        let target: usize = match s.trim() {
            t if t.ends_with('k') => t[..t.len() - 1].parse::<usize>().unwrap() * 1000,
            t if t.ends_with('m') => t[..t.len() - 1].parse::<usize>().unwrap() * 1_000_000,
            t => t.parse().unwrap(),
        };
        let n = ((target as f64 / 6.0).sqrt()).round() as usize;
        let tg = Instant::now();
        let (pos, faces) = cube_sphere(n);
        eprintln!("generated {} polys in {:.1}s", faces.len(), tg.elapsed().as_secs_f64());
        let polys = faces.len();
        let reps = reps_opt.unwrap_or(if polys > 3_000_000 { 3 } else if polys > 800_000 { 5 } else { 12 });
        let cam = Cam::orbit(0.6, 0.4, 4.0, w, h);
        let (c0, t0) = (cpu_secs(), Instant::now());
        let k = time(reps, || key(&pos, &faces));
        let o = time(reps, || occlude(&cam, &pos, &faces, w, h));
        let buf = occlude(&cam, &pos, &faces, w, h);
        let tb = Instant::now();
        let topo = SilhouetteTopo::build(&faces, pos.len()).expect("topology");
        let topo_ms = tb.elapsed().as_secs_f64() * 1e3; // once per mesh change, not per frame
        eprintln!("  silhouette topology build {topo_ms:.1} ms (once per mesh change)");
        let l = time(reps, || outline(&cam, &pos, &faces, &topo, &buf));
        let c = time(reps, || canvas_pass(w as u32, h as u32));
        // full orbit frame, measured end to end
        let orbit = time(reps, || {
            let kk = key(&pos, &faces);
            let b = occlude(&cam, &pos, &faces, w, h);
            let kept = outline(&cam, &pos, &faces, &topo, &b);
            (kk, kept, canvas_pass(w as u32, h as u32))
        });
        let wall = t0.elapsed().as_secs_f64();
        let cpu = (cpu_secs() - c0) / wall * 100.0;
        let rss = proc_kib("VmHWM:") as f64 / 1024.0;
        println!("{:>7} {:>9} {:>6} | {:>8.2} {:>9.2} {:>9.2} {:>9.2} | {:>9.2} {:>8.1} {:>8.1} {:>6.0} {:>6.0} | {:>8.0} {:>8.1}",
            s, polys, 1, k.mean, o.mean, l.mean, c.mean, orbit.mean, 1000.0 / orbit.mean, 1000.0 / orbit.low1, 1000.0 / k.mean, cpu, rss, wall);
        rows.push(format!(
            "{{\"target\":\"{s}\",\"polygons\":{polys},\"objects\":1,\"verts\":{},\"reps\":{reps},\"key_ms\":{:.3},\"occlude_ms\":{:.3},\"outline_ms\":{:.3},\"canvas_ms\":{:.3},\"orbit_frame_ms\":{:.3},\"orbit_frame_min_ms\":{:.3},\"orbit_fps\":{:.2},\"orbit_1pct_low_fps\":{:.2},\"hover_fps\":{:.1},\"cpu_pct\":{:.0},\"peak_rss_mib\":{:.0},\"bench_seconds\":{:.2},\"gpu_pct\":null,\"vram_mib\":null}}",
            pos.len(), k.mean, o.mean, l.mean, c.mean, orbit.mean, orbit.min, 1000.0 / orbit.mean, 1000.0 / orbit.low1, 1000.0 / k.mean, cpu, rss, wall));
    }
    if let Some(dir) = out_dir {
        std::fs::create_dir_all(&dir).unwrap();
        let name = arg("--name").unwrap_or_else(|| "latest".into());
        std::fs::write(format!("{dir}/{name}.json"), format!("[\n{}\n]\n", rows.join(",\n"))).unwrap();
        println!("wrote {dir}/{name}.json");
    }
}
