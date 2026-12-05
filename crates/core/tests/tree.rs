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

/// The outliner order the way it was first written (a document scan per row): the fast version must give the same rows.
fn outliner_order_naive(doc: &forge_core::Document, collapsed: &[ObjectId]) -> Vec<(ObjectId, usize)> {
    let mut out: Vec<(ObjectId, usize)> = Vec::new();
    let mut stack: Vec<(ObjectId, usize)> = roots(doc).into_iter().rev().map(|r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if out.iter().any(|(o, _)| *o == id) {
            continue;
        }
        out.push((id, depth));
        if !collapsed.contains(&id) {
            stack.extend(doc.children_of(id).into_iter().rev().map(|c| (c, depth + 1)));
        }
    }
    out
}

#[test]
fn fast_outliner_order_matches_the_plain_walk_on_a_random_forest() {
    let mut p = Project::new();
    let ids: Vec<ObjectId> = (0..80).map(|i| p.add_mesh_object(&format!("o{i}"), Mesh::cube(1.0)).unwrap()).collect();
    let mut seed = 12345u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    for i in 1..ids.len() {
        // About two thirds get a parent among the objects made before them (parents may have larger or smaller ids after reparenting).
        if next() % 3 != 0 {
            let parent = ids[next() % i];
            p.execute("Parent", SetParent { id: ids[i], parent: Some(parent) }).unwrap();
        }
    }
    for collapsed in [vec![], vec![ids[3], ids[10], ids[40]], ids.iter().step_by(4).copied().collect()] {
        assert_eq!(outliner_order(p.doc(), &collapsed), outliner_order_naive(p.doc(), &collapsed));
    }
}
