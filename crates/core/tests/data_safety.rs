//! Regression tests: bugs that lost work or grew memory without limit.

use forge_core::geometry::glam::Vec3;
use forge_core::geometry::Mesh;
use forge_core::ops::SetTransform;
use forge_core::{DiscardGuard, EditSession, Project, Timeline, Transform};
use std::time::{Duration, Instant};

#[test]
fn timeline_limit_also_bounds_project_history() {
    let mut p = Project::new();
    let id = p.add_mesh_object("m", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    let mut ed = EditSession::open(&p, id).unwrap();
    let mut tl: Timeline<u32> = Timeline::new(4);
    for i in 0..20 {
        if i % 3 == 0 {
            tl.push(&mut p, i); // app-state only steps must not eat document history
        } else if i % 3 == 1 {
            ed.mesh.pos[0][0] = i as f32;
            assert!(tl.commit(&mut ed, &mut p, "e", None).unwrap());
        } else {
            tl.begin(&mut p, "drag", i);
            let t = Transform::from_translation(Vec3::splat(i as f32));
            tl.live(&mut p, Box::new(SetTransform { id, transform: t })).unwrap();
        }
        tl.seal(&mut p);
        assert!(p.history_len() <= 4, "project keeps {} steps", p.history_len());
    }
    let kept = p.history_len();
    let mut undone = 0;
    while tl.undo(&mut p, &mut ed, || 0).is_some() {
        undone += 1;
    }
    assert_eq!(undone, 4);
    assert!(!p.can_undo() && kept > 0);
    while tl.redo(&mut p, &mut ed, || 0).is_some() {}
    assert_eq!(p.history_len(), kept);
}

#[test]
fn a_discard_warning_expires() {
    let mut g = DiscardGuard::default();
    let t = Instant::now();
    assert!(!g.confirm("New", (1, 5), t));
    assert!(g.confirm("New", (1, 5), t + Duration::from_secs(1)));
    // Used up.
    assert!(!g.confirm("New", (1, 5), t + Duration::from_secs(2)));
    // The scene changed since the warning: warn again.
    assert!(!g.confirm("New", (1, 6), t + Duration::from_secs(3)));
    // Another command: warn again.
    assert!(!g.confirm("Open", (1, 6), t + Duration::from_secs(4)));
    // Too long ago: warn again.
    assert!(!g.confirm("Open", (1, 6), t + Duration::from_secs(60)));
    g.clear();
    assert!(!g.confirm("Open", (1, 6), t + Duration::from_secs(61)));
}

#[test]
fn a_save_that_could_not_be_opened_again_is_refused() {
    let path = std::env::temp_dir().join(format!("sage_nan_{}.sage.json", std::process::id()));
    let mut p = Project::new();
    let id = p.add_mesh_object("m", Mesh::cube(1.0)).unwrap();
    p.save_as(&path).unwrap();
    let good = std::fs::read_to_string(&path).unwrap();
    for bad in [f32::NAN, f32::INFINITY] {
        let mut ed = EditSession::open(&p, id).unwrap();
        ed.mesh.pos[0][0] = bad;
        ed.commit(&mut p, "bad").unwrap();
        assert!(p.save_as(&path).is_err(), "saved a file with {bad}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), good, "the good save was overwritten");
        assert!(p.is_dirty());
        p.undo();
    }
    p.execute("bad", SetTransform { id, transform: Transform::from_translation(Vec3::new(f32::NAN, 0.0, 0.0)) }).unwrap();
    assert!(p.save_as(&path).is_err());
    let _ = std::fs::remove_file(&path);
}
