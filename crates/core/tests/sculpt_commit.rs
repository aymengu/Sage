//! Releasing a sculpt stroke: `Timeline::commit_positions` writes only the moved positions, yet makes exactly the
//! same document state and undo step as the full `Timeline::commit`.

use forge_core::geometry::{EditMesh, Mesh};
use forge_core::{EditSession, Project, Timeline};

fn rig(mesh: Mesh) -> (Project, EditSession, Timeline<i32>, forge_core::ObjectId) {
    let mut p = Project::new();
    let id = p.add_mesh_object("Sphere", mesh).unwrap();
    let ed = EditSession::open(&p, id).unwrap();
    (p, ed, Timeline::new(64), id)
}

fn sphere(n: usize) -> Mesh {
    let (pos, faces) = forge_core::geometry::bench_scene::cube_sphere(n);
    EditMesh { pos, faces, ..Default::default() }.to_mesh(None).unwrap()
}

fn doc_mesh(p: &Project, id: forge_core::ObjectId) -> Mesh {
    (**p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap()).clone()
}

fn stroke(ed: &mut EditSession) {
    for (i, v) in ed.mesh.pos.iter_mut().enumerate().filter(|(i, _)| i % 7 == 0) {
        v[2] += 0.01 * (i % 5) as f32;
    }
}

#[test]
fn a_positions_commit_matches_the_full_commit_and_undoes() {
    let (mut p1, mut e1, mut t1, a) = rig(sphere(12));
    let (mut p2, mut e2, mut t2, b) = rig(sphere(12));
    stroke(&mut e1);
    stroke(&mut e2);
    let before = doc_mesh(&p1, a);
    assert!(t1.commit(&mut e1, &mut p1, "Sculpt", None).unwrap());
    assert!(t2.commit_positions(&mut e2, &mut p2, "Sculpt").unwrap());
    assert_eq!(doc_mesh(&p1, a), doc_mesh(&p2, b));
    assert_eq!(t1.len(), t2.len());
    assert!(!e2.is_dirty(&p2) && !e2.is_stale(&p2));
    // Undo puts the old mesh back and the session follows.
    t2.undo(&mut p2, &mut e2, || 0).unwrap();
    assert_eq!(doc_mesh(&p2, b), before);
    assert_eq!(e2.mesh, EditMesh::from_mesh(&before));
    t2.redo(&mut p2, &mut e2, || 0).unwrap();
    assert_eq!(doc_mesh(&p2, b), doc_mesh(&p1, a));
}

#[test]
fn nothing_moved_makes_no_step() {
    let (mut p, mut e, mut t, _) = rig(sphere(4));
    assert!(!t.commit_positions(&mut e, &mut p, "Sculpt").unwrap());
    assert_eq!(t.len(), 0);
}

#[test]
fn other_attributes_and_creases_are_kept() {
    let mut m = Mesh::cube(1.0);
    assert!(m.set_crease(0, 1, 0.75));
    m.points_mut().insert("mask", forge_core::geometry::AttrData::F32(vec![0.5; 8])).unwrap();
    let (mut p, mut e, mut t, id) = rig(m.clone());
    e.mesh.pos[2][0] += 0.25;
    assert!(t.commit_positions(&mut e, &mut p, "Sculpt").unwrap());
    let now = doc_mesh(&p, id);
    assert_eq!(now.crease(0, 1), 0.75);
    assert_eq!(now.points().f32s("mask").unwrap(), m.points().f32s("mask").unwrap());
    assert_eq!(now.positions()[2].x, m.positions()[2].x + 0.25);
}

#[test]
fn a_changed_topology_falls_back_to_the_full_commit() {
    let (mut p, mut e, mut t, id) = rig(Mesh::cube(1.0));
    // A face removed: the counts no longer match, so the full commit runs and stores the new topology.
    e.mesh.faces.pop();
    assert!(t.commit_positions(&mut e, &mut p, "Sculpt").unwrap());
    assert_eq!(doc_mesh(&p, id).face_count(), 5);
}

#[test]
fn wrong_position_count_is_refused_without_change() {
    let (mut p, _, _, id) = rig(Mesh::cube(1.0));
    let before = doc_mesh(&p, id);
    assert!(p.set_mesh_positions(id, "x", &[[0.0; 3]; 3]).is_err());
    assert_eq!(doc_mesh(&p, id), before);
}

/// Not a speed test (timing is not asserted): prints full vs positions commit at 1M quads, run with --nocapture.
#[test]
#[ignore]
fn timing_full_vs_positions_commit_1m() {
    for fast in [false, true] {
        let (mut p, mut e, mut t, _) = rig(sphere(408));
        stroke(&mut e);
        let t0 = std::time::Instant::now();
        if fast {
            t.commit_positions(&mut e, &mut p, "Sculpt").unwrap();
        } else {
            t.commit(&mut e, &mut p, "Sculpt", None).unwrap();
        }
        println!("{} commit, {} faces: {:.1} ms", if fast { "positions" } else { "full" }, e.mesh.faces.len(), t0.elapsed().as_secs_f64() * 1e3);
    }
}
