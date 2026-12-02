use forge_core::document::Transform;
use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::{Batch, RemoveObject, SetSelection, SetTransform, SetVisible};
use forge_core::{Document, ObjectId, Project, evaluate_scene};

fn at(x: f32) -> Transform {
    Transform::from_translation(Vec3::new(x, 0.0, 0.0))
}

#[test]
fn add_undo_redo_restores_same_id() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    assert!(p.doc().object(id).is_some());
    assert_eq!(p.doc().selection(), &[id]);

    assert!(p.undo());
    assert!(p.doc().object(id).is_none());
    assert!(p.doc().selection().is_empty());

    assert!(p.redo());
    assert!(p.doc().object(id).is_some());
    assert_eq!(p.doc().selection(), &[id]);
}

#[test]
fn a_drag_is_one_undo_step() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];

    p.begin_group("Move");
    for i in 1..=50 {
        p.execute("Move", SetTransform { id: cube, transform: at(i as f32 * 0.1) }).unwrap();
    }
    p.end_group();
    assert_eq!(p.doc().object(cube).unwrap().transform.translation.x, 5.0);

    assert!(p.undo()); // ONE undo returns to the start of the drag
    assert_eq!(p.doc().object(cube).unwrap().transform, Transform::IDENTITY);
    assert!(!p.can_undo(), "default scene itself is not an undo step");
    assert!(p.redo());
    assert_eq!(p.doc().object(cube).unwrap().transform.translation.x, 5.0);
}

#[test]
fn cancel_group_rolls_back() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    p.begin_group("Move");
    p.execute("Move", SetTransform { id: cube, transform: at(3.0) }).unwrap();
    p.cancel_group();
    assert_eq!(p.doc().object(cube).unwrap().transform, Transform::IDENTITY);
    assert!(!p.can_undo());
}

#[test]
fn delete_then_undo_restores_object_and_selection() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    p.delete_selected().unwrap();
    assert!(p.doc().object(cube).is_none());
    assert!(p.doc().selection().is_empty());

    p.undo();
    assert!(p.doc().object(cube).is_some());
    assert_eq!(p.doc().selection(), &[cube]);
}

#[test]
fn failed_batch_changes_nothing() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    let before = p.doc().clone();
    let r = p.execute(
        "Bad",
        Batch::new(vec![
            Box::new(SetVisible { id: cube, visible: false }),
            Box::new(RemoveObject { id: ObjectId(9999) }), // fails -> rollback
        ]),
    );
    assert!(r.is_err());
    assert_eq!(p.doc(), &before);
    assert!(!p.can_undo());
}

#[test]
fn new_edit_clears_redo() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    p.execute("a", SetVisible { id: cube, visible: false }).unwrap();
    p.undo();
    assert!(p.can_redo());
    p.execute("b", SetSelection { ids: vec![] }).unwrap();
    assert!(!p.can_redo());
}

#[test]
fn json_round_trip() {
    let p = Project::default_scene();
    let json = p.doc().to_json().unwrap();
    let back = Document::from_json(&json).unwrap();
    assert_eq!(p.doc(), &back);
}

#[test]
fn ids_are_never_reused() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    p.undo();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    assert_ne!(a, b);
}

#[test]
fn evaluation_skips_hidden_and_yields_geometry() {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    let ev = evaluate_scene(p.doc());
    assert_eq!(ev.len(), 3);
    assert_eq!(ev.iter().filter(|e| e.geometry.mesh.is_some()).count(), 1);

    p.execute("hide", SetVisible { id: cube, visible: false }).unwrap();
    assert_eq!(evaluate_scene(p.doc()).len(), 2);
}

#[test]
fn revision_tracks_changes() {
    let mut p = Project::default_scene();
    let r0 = p.revision();
    let cube = p.doc().selection()[0];
    p.execute("x", SetVisible { id: cube, visible: false }).unwrap();
    assert!(p.revision() > r0);
    let r1 = p.revision();
    p.undo();
    assert!(p.revision() > r1);
}

#[test]
fn default_camera_and_light_are_undoable_and_leave_selection_alone() {
    let mut p = Project::new();
    let cam = p.add_default_camera().unwrap();
    let cube = p.add_mesh_object("Cube", forge_core::geometry::Mesh::cube(1.0)).unwrap();
    let light = p.add_default_light().unwrap();
    assert_eq!(p.doc().objects().count(), 3);
    assert_eq!(p.doc().selection(), &[cube]);
    assert_ne!(cam, light);
    p.undo();
    assert!(p.doc().object(light).is_none());
    assert!(p.doc().object(cam).is_some());
}
