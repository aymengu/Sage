//! Hierarchy queries for the outliner (headless).

use forge_core::geometry::Mesh;
use forge_core::ops::SetParent;
use forge_core::{ObjectId, Project, ancestors, can_parent, descendants, outliner_order, roots};

/// a(b(d), c), e
fn scene() -> (Project, [ObjectId; 5]) {
    let mut p = Project::new();
    let a = p.add_mesh_object("a", Mesh::cube(1.0)).unwrap();
    let b = p.add_mesh_object("b", Mesh::cube(1.0)).unwrap();
    let c = p.add_mesh_object("c", Mesh::cube(1.0)).unwrap();
    let d = p.add_mesh_object("d", Mesh::cube(1.0)).unwrap();
    let e = p.add_mesh_object("e", Mesh::cube(1.0)).unwrap();
    for (id, parent) in [(b, a), (c, a), (d, b)] {
        p.execute("Parent", SetParent { id, parent: Some(parent) }).unwrap();
    }
    (p, [a, b, c, d, e])
}

#[test]
fn roots_descendants_and_ancestors() {
    let (p, [a, b, c, d, e]) = scene();
    assert_eq!(roots(p.doc()), vec![a, e]);
    assert_eq!(descendants(p.doc(), a), vec![b, d, c], "parents before children");
    assert_eq!(descendants(p.doc(), d), vec![]);
    assert_eq!(ancestors(p.doc(), d), vec![b, a]);
    assert_eq!(ancestors(p.doc(), a), vec![]);
}

#[test]
fn outliner_rows_are_depth_first_with_depths_and_can_collapse() {
    let (p, [a, b, c, d, e]) = scene();
    assert_eq!(outliner_order(p.doc(), &[]), vec![(a, 0), (b, 1), (d, 2), (c, 1), (e, 0)]);
    assert_eq!(outliner_order(p.doc(), &[b]), vec![(a, 0), (b, 1), (c, 1), (e, 0)]);
    assert_eq!(outliner_order(p.doc(), &[a]), vec![(a, 0), (e, 0)]);
}

#[test]
fn drop_targets_refuse_self_descendants_and_missing() {
    let (p, [a, b, _c, d, e]) = scene();
    assert!(can_parent(p.doc(), d, Some(e)));
    assert!(can_parent(p.doc(), d, None));
    assert!(!can_parent(p.doc(), a, Some(a)));
    assert!(!can_parent(p.doc(), a, Some(d)), "a cannot go under its own grandchild");
    assert!(!can_parent(p.doc(), b, Some(ObjectId(9999))));
    assert!(!can_parent(p.doc(), ObjectId(9999), None));
    // and it agrees with what the op really accepts
    let mut q = p;
    assert!(q.execute("Parent", SetParent { id: a, parent: Some(d) }).is_err());
    assert!(q.execute("Parent", SetParent { id: d, parent: Some(e) }).is_ok());
}
