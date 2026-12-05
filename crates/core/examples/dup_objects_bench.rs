//! Object Mode Shift+D with many objects: the document side of it. For K selected cube objects it times
//! `Project::duplicate_ops_many` (naming + op list), running the batch (one undo step), then 60 mouse events of G
//! (one `SetTransform` per copy per event, in one group) and closing the group.
//! `cargo run --release -p forge-core --example dup_objects_bench -- 100 1000 5000`
use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::Batch;
use forge_core::Project;
use std::time::Instant;

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let sizes = if sizes.is_empty() { vec![100, 1000, 5000] } else { sizes };
    for k in sizes {
        let mut p = Project::new();
        let ids: Vec<_> = (0..k).map(|i| p.add_mesh_object("Cube", Mesh::cube(1.0)).map(|id| (i, id)).unwrap().1).collect();
        let t = Instant::now();
        let (ops, pairs) = p.duplicate_ops_many(&ids).unwrap();
        let name_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.execute("Duplicate", Batch::new(ops)).unwrap();
        let run_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.undo();
        let undo_dup_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.redo();
        let redo_dup_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let rows = forge_core::outliner_order(p.doc(), &[]).len();
        let outliner_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.begin_group("Move");
        for ev in 0..60 {
            let tr = Transform::from_translation(Vec3::new(ev as f32 * 0.01, 0.0, 0.0));
            p.set_transforms_live(pairs.iter().map(|(_, c)| (*c, tr)).collect()).unwrap();
        }
        let move_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.end_group();
        let end_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        p.undo();
        let undo_ms = t.elapsed().as_secs_f64() * 1e3;
        println!("{k:>6} objects: names+ops {name_ms:9.2} ms | run batch {run_ms:7.2} ms | undo dup {undo_dup_ms:8.2} ms | redo dup {redo_dup_ms:8.2} ms | outliner rows ({rows}) {outliner_ms:8.2} ms (EVERY frame) | 60 events {move_ms:8.2} ms ({:.3} ms/event) | end group {end_ms:6.2} ms | undo move {undo_ms:7.2} ms", move_ms / 60.0);
    }
}
