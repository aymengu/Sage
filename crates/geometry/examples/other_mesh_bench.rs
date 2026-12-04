//! Replica of the per-frame CPU work the app does for ONE non-active mesh of a multi-object scene
//! (`world_mesh` x3 [occluder scene, outline, picking...] + `gpu_geometry`), old vs new (#171).
//! OLD = faces rebuilt as `Vec<Vec<usize>>` on every `world_mesh` call, `Vec<Vec<u32>>` + hash on every `gpu_geometry`.
//! NEW = the face lists kept per mesh (keyed on `Arc` identity) and only the transformed points rebuilt.
//! `cargo run --release -p forge-geometry --example other_mesh_bench -- 100000 500000 1000000`
use forge_geometry::mesh::Mesh;
use glam::Vec3;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

fn grid(n: usize) -> Mesh {
    let mut pos = Vec::with_capacity((n + 1) * (n + 1));
    for y in 0..=n {
        for x in 0..=n {
            pos.push(Vec3::new(x as f32, y as f32, ((x * y) % 7) as f32 * 0.1));
        }
    }
    let mut polys: Vec<[u32; 4]> = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let a = (y * (n + 1) + x) as u32;
            polys.push([a, a + 1, a + n as u32 + 2, a + n as u32 + 1]);
        }
    }
    let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
    Mesh::from_polygons(pos, &refs).unwrap()
}

thread_local! {
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.5) };
}

fn xf(p: [f32; 3]) -> [f32; 3] {
    let k = SCALE.with(|s| s.get());
    [p[0] * k + 2.0, p[1] * k - 1.0, p[2] * k]
}

struct Wm {
    verts: Vec<[f32; 3]>,
    faces: Vec<Vec<usize>>,
    loose: Vec<(usize, usize)>,
}

fn old_world_mesh(m: &Mesh) -> Wm {
    Wm {
        verts: m.positions().iter().map(|p| xf(p.to_array())).collect(),
        faces: m.iter_faces().map(|f| f.iter().map(|k| *k as usize).collect()).collect(),
        loose: m.loose_edges().iter().map(|(a, b)| (*a as usize, *b as usize)).collect(),
    }
}

fn old_gpu_geometry(m: &Mesh) -> (Vec<Vec3>, Vec<Vec<u32>>, Vec<u32>) {
    let wm = old_world_mesh(m);
    let verts: Vec<Vec3> = wm.verts.iter().map(|p| Vec3::from(*p)).collect();
    let polys: Vec<Vec<u32>> = wm.faces.iter().map(|f| f.iter().map(|k| *k as u32).collect()).collect();
    let mut key: Vec<u32> = vec![];
    for p in &verts {
        key.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
    }
    let mut topo: u32 = 0x811c_9dc5;
    for f in &polys {
        for v in f {
            topo = (topo ^ *v).wrapping_mul(16_777_619);
        }
        topo = (topo ^ 0xffff).wrapping_mul(16_777_619);
    }
    key.push(topo);
    (verts, polys, key)
}

struct Topo {
    mesh: Arc<Mesh>,
    faces: Rc<Vec<Vec<usize>>>,
    loose: Rc<Vec<(usize, usize)>>,
    polys: std::cell::OnceCell<(Rc<Vec<Vec<u32>>>, u32)>,
    serial: u64,
    world: std::cell::RefCell<Option<([u32; 12], Rc<Vec<[f32; 3]>>)>>,
}

fn probe() -> [u32; 12] {
    let mut o = [0u32; 12];
    for (k, p) in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].into_iter().enumerate() {
        let w = xf(p);
        for j in 0..3 {
            o[k * 3 + j] = w[j].to_bits();
        }
    }
    o
}

/// #172: world points cached per transform probe, short GPU key (serial + probe), data only on demand.
fn v2_world_mesh(cache: &mut Vec<Rc<Topo>>, m: &Arc<Mesh>) -> (Rc<Vec<[f32; 3]>>, Rc<Vec<Vec<usize>>>) {
    let t = topo_of(cache, m);
    let pr = probe();
    let hit = t.world.borrow().as_ref().filter(|(k, _)| *k == pr).map(|(_, v)| v.clone());
    let v = hit.unwrap_or_else(|| {
        let v: Rc<Vec<[f32; 3]>> = Rc::new(m.positions().iter().map(|p| xf(p.to_array())).collect());
        *t.world.borrow_mut() = Some((pr, v.clone()));
        v
    });
    (v, t.faces.clone())
}

fn v2_key(cache: &mut Vec<Rc<Topo>>, m: &Arc<Mesh>) -> Vec<u32> {
    let t = topo_of(cache, m);
    let mut k = vec![t.serial as u32, (t.serial >> 32) as u32];
    k.extend(probe());
    k
}

fn topo_of(cache: &mut Vec<Rc<Topo>>, mesh: &Arc<Mesh>) -> Rc<Topo> {
    if let Some(i) = cache.iter().position(|t| Arc::ptr_eq(&t.mesh, mesh)) {
        let t = cache.remove(i);
        cache.insert(0, t.clone());
        return t;
    }
    let t = Rc::new(Topo {
        mesh: mesh.clone(),
        faces: Rc::new(mesh.iter_faces().map(|f| f.iter().map(|k| *k as usize).collect()).collect()),
        loose: Rc::new(mesh.loose_edges().iter().map(|(a, b)| (*a as usize, *b as usize)).collect()),
        polys: std::cell::OnceCell::new(),
        serial: 1,
        world: std::cell::RefCell::new(None),
    });
    cache.insert(0, t.clone());
    t
}

struct NewWm {
    verts: Vec<[f32; 3]>,
    faces: Rc<Vec<Vec<usize>>>,
    loose: Rc<Vec<(usize, usize)>>,
}

fn new_world_mesh(cache: &mut Vec<Rc<Topo>>, m: &Arc<Mesh>) -> NewWm {
    let t = topo_of(cache, m);
    NewWm { verts: m.positions().iter().map(|p| xf(p.to_array())).collect(), faces: t.faces.clone(), loose: t.loose.clone() }
}

fn new_gpu_geometry(cache: &mut Vec<Rc<Topo>>, m: &Arc<Mesh>) -> (Vec<Vec3>, Rc<Vec<Vec<u32>>>, Vec<u32>) {
    let verts: Vec<Vec3> = m.positions().iter().map(|p| Vec3::from(xf(p.to_array()))).collect();
    let t = topo_of(cache, m);
    let (polys, hash) = t.polys.get_or_init(|| {
        let polys: Vec<Vec<u32>> = t.faces.iter().map(|f| f.iter().map(|k| *k as u32).collect()).collect();
        let mut h: u32 = 0x811c_9dc5;
        for f in &polys {
            for v in f {
                h = (h ^ *v).wrapping_mul(16_777_619);
            }
            h = (h ^ 0xffff).wrapping_mul(16_777_619);
        }
        (Rc::new(polys), h)
    });
    let mut key: Vec<u32> = Vec::with_capacity(verts.len() * 3 + 1);
    for p in &verts {
        key.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
    }
    key.push(*hash);
    (verts, polys.clone(), key)
}

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let sizes = if sizes.is_empty() { vec![100_000, 500_000, 1_000_000] } else { sizes };
    let reps = 7;
    println!("{:>10} | {:>13} | {:>13} | {:>13} | {:>8}", "faces", "old (<=#170)", "#171 cache", "#172 cache", "old/#172");
    for want in sizes {
        let n = (want as f64).sqrt().round() as usize;
        let mesh = Arc::new(grid(n));
        let faces = mesh.face_count();
        // Same results first: the hash key, the polygons and the world faces must be identical.
        let mut cache = Vec::new();
        let (ov, op, ok) = old_gpu_geometry(&mesh);
        let (nv, np, nk) = new_gpu_geometry(&mut cache, &mesh);
        assert_eq!(ov, nv);
        assert_eq!(&op, &*np);
        assert_eq!(ok, nk);
        assert_eq!(old_world_mesh(&mesh).faces, *new_world_mesh(&mut cache, &mesh).faces);
        // #172 equivalence: cached points equal fresh ones, the key moves with the transform and with nothing else.
        let (w1, _) = v2_world_mesh(&mut cache, &mesh);
        assert_eq!(*w1, old_world_mesh(&mesh).verts);
        let k1 = v2_key(&mut cache, &mesh);
        assert_eq!(k1, v2_key(&mut cache, &mesh));
        SCALE.with(|s| s.set(2.0));
        assert_ne!(k1, v2_key(&mut cache, &mesh), "a moved object must change the key");
        let (w2, _) = v2_world_mesh(&mut cache, &mesh);
        assert_eq!(*w2, old_world_mesh(&mesh).verts, "cache must follow the transform");
        SCALE.with(|s| s.set(1.5));
        let (mut old_min, mut new_min, mut v2_min) = (f64::MAX, f64::MAX, f64::MAX);
        for _ in 0..reps {
            let t = Instant::now();
            // 3 world_mesh calls + 1 gpu_geometry per frame
            let a = old_world_mesh(&mesh);
            let b = old_world_mesh(&mesh);
            let c = old_world_mesh(&mesh);
            let g = old_gpu_geometry(&mesh);
            std::hint::black_box((&a.verts, &b.faces, &c.loose, &g.2));
            old_min = old_min.min(t.elapsed().as_secs_f64() * 1e3);
            drop((a, b, c, g));
            let t = Instant::now();
            let a = new_world_mesh(&mut cache, &mesh);
            let b = new_world_mesh(&mut cache, &mesh);
            let c = new_world_mesh(&mut cache, &mesh);
            let g = new_gpu_geometry(&mut cache, &mesh);
            std::hint::black_box((&a.verts, &b.faces, &c.loose, &g.2));
            new_min = new_min.min(t.elapsed().as_secs_f64() * 1e3);
            drop((a, b, c, g));
            let t = Instant::now();
            let a = v2_world_mesh(&mut cache, &mesh);
            let b = v2_world_mesh(&mut cache, &mesh);
            let c = v2_world_mesh(&mut cache, &mesh);
            let k = v2_key(&mut cache, &mesh);
            std::hint::black_box((&a.0, &b.1, &c.0, &k));
            v2_min = v2_min.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("{faces:>10} | {old_min:>13.2} | {new_min:>13.2} | {v2_min:>13.3} | {:>7.0}x", old_min / v2_min);
    }
}
