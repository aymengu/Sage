//! Project files do not carry meshes that no object uses (headless).

use forge_core::geometry::Mesh;
use forge_core::ops::SetSelection;
use forge_core::{Document, Project};

#[test]
fn deleted_and_joined_objects_leave_no_mesh_in_the_file() {
    let mut p = Project::new();
    let a = p.add_mesh_object("A", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("B", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("C", Mesh::cube(1.0)).unwrap();
    p.join_objects(a, &[b]).unwrap();
    p.execute("Select", SetSelection { ids: vec![c] }).unwrap();
    p.delete_selected().unwrap();
    assert_eq!(p.doc().unused_meshes().len(), 2, "the document keeps them so undo can work");

    let dir = std::env::temp_dir().join(format!("sage-prune-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("scene.json");
    p.save_file(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let loaded = Document::load_json(&text).unwrap();
    assert!(loaded.unused_meshes().is_empty());
    assert!(loaded.mesh(p.mesh_id_of(a).unwrap()).is_some());
    assert_eq!(loaded.objects().count(), 1);
    assert!(text.len() < p.doc().to_json().unwrap().len());
    let _ = std::fs::remove_dir_all(&dir);

    // Undo still brings the deleted object back with its mesh.
    assert!(p.undo());
    assert!(p.doc().unused_meshes().len() == 1);
}

#[test]
fn a_scene_without_waste_is_saved_as_it_is() {
    let p = Project::default_scene();
    assert!(p.doc().unused_meshes().is_empty());
    assert_eq!(p.doc().without_unused_meshes(), *p.doc());
}
