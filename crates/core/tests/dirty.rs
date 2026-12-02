//! `Project::is_dirty` / `mark_saved` / `save_as` (README step 6 / item 6: a dirty flag for Save /
//! Open). Dirty means "differs from the saved state", so undoing back to it is clean again.

use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::SetTransform;
use forge_core::Project;

fn mv(p: &mut Project, id: forge_core::ObjectId, x: f32) {
    p.execute("Move", SetTransform { id, transform: Transform::from_translation(Vec3::new(x, 0.0, 0.0)) }).unwrap();
}

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sage-dirty-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_new_or_opened_project_is_clean_and_an_edit_makes_it_dirty() {
    let mut p = Project::new();
    assert!(!p.is_dirty());
    p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    assert!(p.is_dirty());
    let d = dir("open");
    let f = d.join("a.json");
    p.save_as(&f).unwrap();
    assert!(!p.is_dirty());
    let q = Project::open_file(&f).unwrap();
    assert!(!q.is_dirty(), "an opened file is the saved state");
}

#[test]
fn undo_back_to_the_saved_state_is_clean_and_redo_is_dirty_again() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.mark_saved();
    mv(&mut p, a, 1.0);
    mv(&mut p, a, 2.0);
    assert!(p.is_dirty());
    assert!(p.undo());
    assert!(p.is_dirty(), "one step away");
    assert!(p.undo());
    assert!(!p.is_dirty(), "back at the saved state");
    assert!(p.redo());
    assert!(p.is_dirty());
    assert!(p.undo());
    assert!(!p.is_dirty());
}

#[test]
fn undoing_past_the_saved_state_is_dirty_and_a_new_edit_forgets_the_old_future() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    mv(&mut p, a, 1.0);
    p.mark_saved(); // saved after the move
    assert!(p.undo());
    assert!(p.is_dirty(), "before the saved state");
    mv(&mut p, a, 5.0); // new branch: the saved state is no longer reachable by redo
    assert!(p.is_dirty());
    assert!(!p.redo());
    assert!(p.undo());
    assert!(p.is_dirty(), "the saved state lives on the dropped branch");
}

#[test]
fn groups_and_cancelled_groups() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.mark_saved();
    p.begin_group("Drag");
    mv(&mut p, a, 1.0);
    mv(&mut p, a, 2.0);
    assert!(p.is_dirty(), "dirty while the drag is going on");
    p.cancel_group();
    assert!(!p.is_dirty(), "Esc: back to the saved state");
    p.begin_group("Drag");
    mv(&mut p, a, 3.0);
    p.end_group();
    assert!(p.is_dirty());
    assert!(p.undo());
    assert!(!p.is_dirty(), "the whole group is one step");
}

#[test]
fn a_failed_save_leaves_the_project_dirty() {
    let mut p = Project::new();
    p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let d = dir("fail");
    assert!(p.save_as(&d.join("no-such-folder").join("a.json")).is_err());
    assert!(p.is_dirty());
}

#[test]
fn clearing_history_keeps_the_dirty_flag_honest() {
    let mut p = Project::new();
    let a = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.mark_saved();
    mv(&mut p, a, 1.0);
    p.clear_history();
    assert!(p.is_dirty(), "the change is still there, just not undoable");
    p.mark_saved();
    assert!(!p.is_dirty());
}
