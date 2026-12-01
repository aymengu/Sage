//! The edit-mode session: a working copy that becomes ONE undo step, with selection that follows undo.

use forge_core::document::Transform;
use forge_core::geometry::glam::Vec3;
use forge_core::geometry::{EditMesh, Mesh, SelectMode, Selection};
use forge_core::ops::SetTransform;
use forge_core::{EditSession, ObjectId, OpError, Project};

fn setup() -> (Project, ObjectId, EditSession) {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let s = EditSession::open(&p, id).unwrap();
    (p, id, s)
}

fn top(m: &EditMesh) -> usize {
    m.faces.iter().position(|f| f.iter().all(|v| m.pos[*v][2] > 0.0)).unwrap()
}

/// What the app's Extrude does: checkpoint, change the working copy, reselect, commit.
fn extrude_top(p: &mut Project, s: &mut EditSession) {
    s.checkpoint();
    let face = top(&s.mesh);
    let sel = s.select.clone();
    let new = s.mesh.extrude(&sel).unwrap();
    for v in &new {
        s.mesh.pos[*v][2] += 1.0;
    }
    s.select = Selection::from_faces(&s.mesh, &[face].into_iter().collect());
    assert!(s.commit(p, "Extrude").unwrap());
}

fn pick_top(s: &mut EditSession) {
    s.mode = SelectMode::Face;
    s.select = Selection::none(s.mesh.pos.len()).toggle_face(&s.mesh, top(&s.mesh));
}

#[test]
fn opening_reads_the_document_mesh_and_a_fresh_session_is_clean() {
    let (p, id, s) = setup();
    assert_eq!(s.object(), Some(id));
    assert_eq!(s.mesh, EditMesh::from_mesh(&Mesh::cube(1.0)));
    assert!(!s.is_dirty(&p) && !s.is_stale(&p));
    assert_eq!(s.select.vert_count(), 0);
}

#[test]
fn a_detached_session_edits_but_will_not_commit() {
    let mut s = EditSession::detached(EditMesh::from_mesh(&Mesh::cube(1.0)));
    s.mesh.pos[0] = [9.0; 3];
    let mut p = Project::new();
    assert!(matches!(s.commit(&mut p, "x"), Err(OpError::EditRefused(_))));
    assert_eq!(s.mesh.pos[0], [9.0; 3], "a refused commit keeps the work");
}

#[test]
fn many_live_changes_then_one_commit_is_one_undo_step() {
    let (mut p, id, mut s) = setup();
    let before = p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap().clone();
    s.checkpoint();
    for i in 1..=200 {
        s.mesh.pos[0] = [-1.0, -1.0, -1.0 - i as f32 * 0.01]; // a drag: 200 mouse moves
    }
    assert!(s.is_dirty(&p));
    assert_eq!(p.revision(), 1, "nothing reached the document while dragging");
    assert!(s.commit(&mut p, "Move").unwrap());
    assert!(!s.is_dirty(&p) && !s.is_stale(&p));
    assert!(p.undo());
    assert_eq!(p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap().positions()[0], before.positions()[0]);
    assert_eq!(p.undo_label(), Some("Add Cube"));
}

#[test]
fn an_unchanged_working_copy_makes_no_step() {
    let (mut p, _, mut s) = setup();
    let rev = p.revision();
    s.checkpoint();
    assert!(!s.commit(&mut p, "Nothing").unwrap());
    assert_eq!(p.revision(), rev);
}

#[test]
fn undo_and_redo_bring_back_the_selection_even_across_a_topology_change() {
    let (mut p, _, mut s) = setup();
    pick_top(&mut s);
    let picked = s.select.clone();
    extrude_top(&mut p, &mut s); // 8 -> 12 vertices, new selection
    let after = s.select.clone();
    assert_eq!(s.mesh.pos.len(), 12);

    assert!(p.undo());
    assert!(s.is_stale(&p));
    s.refresh(&p);
    assert_eq!((s.mesh.pos.len(), s.mode), (8, SelectMode::Face));
    assert_eq!(s.select, picked, "Ctrl Z returns the selection the extrude started with");

    assert!(p.redo());
    s.refresh(&p);
    assert_eq!(s.mesh.pos.len(), 12);
    assert_eq!(s.select, after, "Ctrl Shift Z returns the selection the extrude left");
}

#[test]
fn discard_returns_to_the_document_and_the_starting_selection() {
    let (p, _, mut s) = setup();
    pick_top(&mut s);
    let picked = s.select.clone();
    s.checkpoint();
    s.mesh.pos[3] = [7.0; 3];
    s.select = Selection::none(8); // the tool changed the selection too
    assert!(s.is_dirty(&p));
    s.discard(&p);
    assert!(!s.is_dirty(&p));
    assert_eq!(s.select, picked);
    assert_eq!(p.undo_label(), Some("Add Cube"));
}

#[test]
fn a_change_to_other_objects_does_not_make_the_session_stale() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    let mut s = EditSession::open(&p, cube).unwrap();
    p.execute("Move", SetTransform { id: cube, transform: Transform::from_translation(Vec3::X) }).unwrap();
    assert!(!s.is_stale(&p), "moving the object does not change its mesh");
    p.undo();
    assert!(!s.is_stale(&p));
    s.mesh.pos[0] = [3.0; 3];
    assert!(s.commit(&mut p, "Move vertex").unwrap(), "committing still works after unrelated steps");
}

#[test]
fn refresh_keeps_a_fitting_selection_and_clears_one_that_no_longer_fits() {
    let (mut p, id, mut s) = setup();
    s.select = Selection::none(8).toggle_vert(&s.mesh, 6);
    // Someone else (a script, another session) moves a vertex: same size, selection is kept.
    p.edit_mesh(id, "Script", |m| {
        m.pos[0] = [5.0; 3];
        Ok(())
    })
    .unwrap();
    assert!(s.is_stale(&p));
    s.refresh(&p);
    assert_eq!(s.mesh.pos[0], [5.0; 3]);
    assert_eq!(s.select.vert_count(), 1);
    // ... then the mesh shrinks to 3 vertices and vertex 6 is gone: nothing valid remains selected.
    p.edit_mesh(id, "Script", |m| {
        *m = EditMesh::from_mesh(&Mesh::from_polygons(vec![Vec3::ZERO, Vec3::X, Vec3::Y], &[&[0, 1, 2]]).unwrap());
        Ok(())
    })
    .unwrap();
    s.refresh(&p);
    assert_eq!((s.mesh.pos.len(), s.select.verts.len(), s.select.vert_count()), (3, 3, 0));
}

#[test]
fn remembered_selections_are_bounded() {
    let (mut p, _, mut s) = setup();
    for i in 1..=200 {
        s.checkpoint();
        s.mesh.pos[0][2] = -1.0 - i as f32 * 0.001;
        s.commit(&mut p, "Move").unwrap();
    }
    // Undoing everything still works; the oldest selections were forgotten, not the mesh states.
    let mut n = 0;
    while p.undo() {
        n += 1;
    }
    assert_eq!(n, 201, "200 moves and the step that added the cube");
    assert!(!s.exists(&p), "undone back to before the cube existed: nothing left to edit");
    assert!(!s.is_stale(&p));
    let kept = s.mesh.clone();
    s.refresh(&p);
    assert_eq!(s.mesh, kept, "refreshing a vanished object changes nothing");
    assert!(EditSession::detached(kept).exists(&p), "a detached session never vanishes");
}
