//! Project files (README What next 0c, core half): a loaded document is CHECKED, not trusted, and a
//! save is atomic. The app does not use this yet.

use forge_core::geometry::Mesh;
use forge_core::geometry::glam::Vec3;
use forge_core::ops::{SetKey, SetTransform};
use forge_core::{Document, LoadError, Project, Transform};
use serde_json::{Value, json};
use std::path::PathBuf;

/// A project with every kind of thing a file can hold: three objects, a mesh, a key, a selection.
fn scene() -> Project {
    let mut p = Project::default_scene();
    let cube = p.doc().selection()[0];
    p.execute("Move", SetTransform { id: cube, transform: Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)) }).unwrap();
    p.execute("Key", SetKey { id: cube, frame: 5, value: Some(Vec3::X) }).unwrap();
    p
}

fn doc_json(p: &Project) -> Value {
    serde_json::from_str(&p.doc().to_json().unwrap()).unwrap()
}

fn load(v: &Value) -> Result<Document, LoadError> {
    Document::load_json(&v.to_string())
}

fn temp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("forge-files-{}-{name}", std::process::id()));
    p
}

#[test]
fn a_document_built_through_ops_validates_and_round_trips() {
    let p = scene();
    assert_eq!(p.doc().validate(), Ok(()));
    let back = Document::load_json(&p.doc().to_json().unwrap()).unwrap();
    assert_eq!(&back, p.doc());
}

#[test]
fn an_empty_document_loads() {
    assert!(Document::load_json(&Document::default().to_json().unwrap()).is_ok());
}

#[test]
fn text_that_is_not_a_document_is_refused() {
    assert!(matches!(Document::load_json("not json"), Err(LoadError::Json(_))));
    assert!(matches!(Document::load_json("{}"), Err(LoadError::Json(_))));
}

#[test]
fn a_newer_format_is_refused() {
    let mut v = doc_json(&scene());
    v["format_version"] = 999.into();
    assert_eq!(load(&v), Err(LoadError::NewerVersion { found: 999, supported: 1 }));
}

#[test]
fn a_damaged_mesh_is_refused_instead_of_panicking_later() {
    let mut v = doc_json(&scene());
    let mesh = v["meshes"].as_object_mut().unwrap().values_mut().next().unwrap();
    mesh["corner_points"][0] = 9999.into();
    assert!(matches!(load(&v), Err(LoadError::BadMesh { .. })));
}

#[test]
fn an_object_whose_mesh_is_missing_is_refused() {
    let mut v = doc_json(&scene());
    v["meshes"] = json!({});
    assert!(matches!(load(&v), Err(LoadError::MissingMesh { .. })));
}

#[test]
fn a_missing_parent_and_a_parent_cycle_are_refused() {
    let mut v = doc_json(&scene());
    let ids: Vec<String> = v["objects"].as_object().unwrap().keys().cloned().collect();
    let (a, b) = (&ids[0], &ids[1]);

    let mut missing = v.clone();
    missing["objects"][a]["parent"] = 4242.into();
    assert!(matches!(load(&missing), Err(LoadError::MissingParent { .. })));

    v["objects"][a]["parent"] = b.parse::<u64>().unwrap().into();
    v["objects"][b]["parent"] = a.parse::<u64>().unwrap().into();
    assert!(matches!(load(&v), Err(LoadError::BrokenHierarchy(_))));
}

#[test]
fn an_id_counter_below_the_ids_in_use_is_refused_because_ids_must_never_repeat() {
    let mut v = doc_json(&scene());
    v["next_id"] = 1.into();
    assert!(matches!(load(&v), Err(LoadError::IdCounterTooLow { next_id: 1, .. })));
}

#[test]
fn keys_or_selection_for_a_missing_object_are_refused() {
    let mut v = doc_json(&scene());
    v["animation"]["77"] = v["animation"].as_object().unwrap().values().next().unwrap().clone();
    // 77 is also above next_id, which is checked first: raise the counter to reach the real check.
    v["next_id"] = 1000.into();
    assert_eq!(load(&v), Err(LoadError::AnimationForMissingObject(forge_core::ObjectId(77))));

    let mut w = doc_json(&scene());
    w["selection"] = json!([77]);
    w["next_id"] = 1000.into();
    assert_eq!(load(&w), Err(LoadError::SelectionMissing(forge_core::ObjectId(77))));
}

#[test]
fn save_and_open_a_file_keeps_everything_and_starts_with_no_history() {
    let p = scene();
    let path = temp("scene.json");
    p.save_file(&path).unwrap();
    assert!(!PathBuf::from(format!("{}.tmp", path.display())).exists(), "the temp file is gone after the rename");

    let mut q = Project::open_file(&path).unwrap();
    assert_eq!(q.doc(), p.doc());
    assert!(!q.can_undo() && !q.can_redo());

    // Ids keep counting up from the file, never reusing one.
    let cube = q.doc().selection()[0];
    let fresh = q.add_mesh_object("Another", Mesh::cube(1.0)).unwrap();
    assert!(fresh.0 > cube.0);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn opening_a_bad_file_or_a_missing_file_is_an_error_and_a_failed_save_keeps_the_old_one() {
    let path = temp("bad.json");
    std::fs::write(&path, "garbage").unwrap();
    assert!(matches!(Project::open_file(&path), Err(LoadError::Json(_))));
    assert!(matches!(Project::open_file(&temp("does-not-exist.json")), Err(LoadError::Io(_))));

    // A save into a folder that does not exist fails and writes nothing.
    let nowhere = temp("no-such-dir").join("scene.json");
    assert!(matches!(scene().save_file(&nowhere), Err(LoadError::Io(_))));

    // An older good file is replaced whole by a later save.
    let good = temp("good.json");
    Project::default_scene().save_file(&good).unwrap();
    scene().save_file(&good).unwrap();
    assert_eq!(Project::open_file(&good).unwrap().doc(), scene().doc());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&good);
}
