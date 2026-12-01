//! Modeling tools through the document: every edit is an undoable `Project` step.

use forge_core::geometry::glam::Vec3;
use forge_core::geometry::{EditMesh, Mesh, Selection};
use forge_core::{ObjectId, OpError, Project, evaluate_object};
use std::sync::Arc;

fn project_with_cube() -> (Project, ObjectId) {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    (p, id)
}

fn mesh_of(p: &Project, id: ObjectId) -> Arc<Mesh> {
    p.doc().mesh(p.mesh_id_of(id).unwrap()).unwrap().clone()
}

fn top_face(m: &EditMesh) -> usize {
    m.faces.iter().position(|f| f.iter().all(|v| m.pos[*v][2] > 0.0)).unwrap()
}

#[test]
fn an_extrude_is_one_undo_step_and_undo_restores_the_exact_mesh() {
    let (mut p, id) = project_with_cube();
    let before = mesh_of(&p, id);
    let new = p
        .edit_mesh(id, "Extrude", |m| {
            let sel = Selection::none(m.pos.len()).toggle_face(m, top_face(m));
            let new = m.extrude(&sel)?;
            for v in &new {
                m.pos[*v][2] += 1.0;
            }
            Ok(new)
        })
        .unwrap();
    assert_eq!(new.len(), 4);
    let after = mesh_of(&p, id);
    assert_eq!((after.point_count(), after.face_count()), (12, 10));
    assert_eq!(p.undo_label(), Some("Extrude"));

    assert!(p.undo());
    assert!(Arc::ptr_eq(&mesh_of(&p, id), &before), "undo hands back the very same mesh, no copy");
    assert!(p.redo());
    assert_eq!(*mesh_of(&p, id), *after);
}

#[test]
fn a_refused_edit_changes_nothing() {
    let (mut p, id) = project_with_cube();
    let (rev, doc) = (p.revision(), p.doc().clone());
    let history = p.undo_label().map(str::to_owned);
    let err = p.edit_mesh(id, "Extrude", |m| m.extrude(&Selection::none(m.pos.len()))).unwrap_err();
    assert!(matches!(err, OpError::EditRefused(_)), "{err}");
    assert_eq!((p.revision(), p.doc(), p.undo_label().map(str::to_owned)), (rev, &doc, history));
}

#[test]
fn an_edit_that_leaves_a_broken_mesh_is_refused_and_leaves_the_document_alone() {
    let (mut p, id) = project_with_cube();
    let doc = p.doc().clone();
    let err = p
        .edit_mesh(id, "Break", |m| {
            m.faces[0][0] = 999;
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(err, OpError::InvalidMesh(_)), "{err}");
    assert_eq!(p.doc(), &doc);
}

#[test]
fn only_mesh_objects_can_be_edited() {
    let mut p = Project::default_scene();
    let camera = p.doc().objects().find(|(_, o)| o.name == "Camera").unwrap().0;
    assert_eq!(p.edit_mesh(camera, "x", |_| Ok(())).unwrap_err(), OpError::NotAMesh(camera));
    assert_eq!(p.edit_mesh(ObjectId(9999), "x", |_| Ok(())).unwrap_err(), OpError::MissingObject(ObjectId(9999)));
}

#[test]
fn an_edit_that_changes_nothing_is_not_a_history_step() {
    let (mut p, id) = project_with_cube();
    let (rev, label) = (p.revision(), p.undo_label().map(str::to_owned));
    p.edit_mesh(id, "Nudge", |_| Ok(())).unwrap();
    assert_eq!((p.revision(), p.undo_label().map(str::to_owned)), (rev, label));
}

#[test]
fn a_whole_interactive_edit_can_be_one_group() {
    // Extrude, then three drags of the new vertices, then done: one Ctrl Z undoes all of it.
    let (mut p, id) = project_with_cube();
    let before = mesh_of(&p, id);
    p.begin_group("Extrude");
    let new = p
        .edit_mesh(id, "Extrude", |m| {
            let sel = Selection::none(m.pos.len()).toggle_face(m, top_face(m));
            m.extrude(&sel)
        })
        .unwrap();
    for step in 1..=3 {
        p.edit_mesh(id, "Move", |m| {
            for v in &new {
                m.pos[*v][2] = 1.0 + step as f32 * 0.5;
            }
            Ok(())
        })
        .unwrap();
    }
    p.end_group();
    assert_eq!(mesh_of(&p, id).positions()[new[0]].z, 2.5);
    assert!(p.undo());
    assert_eq!(*mesh_of(&p, id), *before);
    assert!(!p.can_undo() || p.undo_label() != Some("Extrude"));
}

#[test]
fn creases_are_edited_and_undone_through_the_document() {
    let (mut p, id) = project_with_cube();
    p.edit_mesh(id, "Crease", |m| {
        m.creases.insert((0, 1), 1.0);
        Ok(())
    })
    .unwrap();
    assert_eq!(mesh_of(&p, id).crease(0, 1), 1.0);
    p.undo();
    assert_eq!(mesh_of(&p, id).crease(0, 1), 0.0);
}

#[test]
fn the_edited_mesh_is_what_evaluation_and_saving_see() {
    let (mut p, id) = project_with_cube();
    p.edit_mesh(id, "Move", |m| {
        m.pos[0] = [-5.0, -5.0, -5.0];
        Ok(())
    })
    .unwrap();
    let ev = evaluate_object(p.doc(), id).unwrap();
    assert_eq!(ev.geometry.mesh.as_ref().unwrap().positions()[0], Vec3::splat(-5.0));
    let reloaded = forge_core::Document::from_json(&p.doc().to_json().unwrap()).unwrap();
    assert_eq!(&reloaded, p.doc());
}
