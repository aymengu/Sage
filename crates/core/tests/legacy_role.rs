//! Files written while objects had a `role` (the removed Test world flag, `"role": "EndlessWorld"`) still load:
//! the key is ignored and the object is an ordinary one.

use forge_core::geometry::Mesh;
use forge_core::{Document, Project};
use serde_json::{Value, json};

/// Gives every object of the file a `role`, as the old format did.
fn add_roles(v: &mut Value) -> usize {
    match v {
        Value::Object(m) => {
            let mut n = 0;
            if m.contains_key("visible") && m.contains_key("parent") && m.contains_key("transform") {
                m.insert("role".into(), json!("EndlessWorld"));
                n += 1;
            }
            n + m.values_mut().map(add_roles).sum::<usize>()
        }
        Value::Array(a) => a.iter_mut().map(add_roles).sum(),
        _ => 0,
    }
}

#[test]
fn an_old_file_with_a_role_loads_and_the_role_is_gone_on_save() {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    let mut value: Value = serde_json::from_str(&p.doc().to_json().unwrap()).unwrap();
    assert!(add_roles(&mut value) >= 1, "the test must really add a role to the object");
    assert!(value.to_string().contains("EndlessWorld"));

    let doc = Document::load_json(&value.to_string()).expect("a legacy `role` key is ignored");
    assert_eq!(doc.object(id).unwrap().name, "Cube");
    assert!(!doc.to_json().unwrap().contains("role"), "roles are not written any more");
}
