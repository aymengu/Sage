//! Read-only questions about the object hierarchy (outliner order, descendants, ancestors, selection
//! helpers). Pure functions of a `Document`; cycle-safe (a broken file cannot loop them).

use crate::document::Document;
use crate::ids::ObjectId;

/// Top-level objects (no parent, or a parent that does not exist), in id order.
pub fn roots(doc: &Document) -> Vec<ObjectId> {
    doc.objects().filter(|(_, o)| o.parent.is_none_or(|p| doc.object(p).is_none())).map(|(id, _)| id).collect()
}

/// Every object below `id` (children, grandchildren, ...), parents before children, siblings in id
/// order. `id` itself is not included. Empty for an unknown id.
pub fn descendants(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    let mut out = Vec::new();
    let mut stack: Vec<ObjectId> = doc.children_of(id).into_iter().rev().collect();
    while let Some(next) = stack.pop() {
        if next == id || out.contains(&next) {
            continue; // a cycle in a broken document
        }
        out.push(next);
        stack.extend(doc.children_of(next).into_iter().rev());
    }
    out
}

/// The parents of `id` from the nearest to the top (`id` itself is not included).
pub fn ancestors(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    let mut out = Vec::new();
    let mut cur = doc.object(id).and_then(|o| o.parent);
    while let Some(p) = cur {
        if p == id || out.contains(&p) || doc.object(p).is_none() {
            break;
        }
        out.push(p);
        cur = doc.object(p).and_then(|o| o.parent);
    }
    out
}

/// The outliner's rows: every object once, depth first, a parent right before its children, siblings
/// in id order, with its depth (0 = top level). Objects collapsed under `collapsed` hide their
/// descendants.
pub fn outliner_order(doc: &Document, collapsed: &[ObjectId]) -> Vec<(ObjectId, usize)> {
    // The children of every object, found in ONE pass over the document (ids in order, so siblings stay in id
    // order). The outliner asks this on every frame: asking `children_of` per row scanned the whole document each
    // time and checking the output list for repeats did too, about K^2 for K objects (8000 objects 240 ms).
    let mut kids: std::collections::HashMap<ObjectId, Vec<ObjectId>> = std::collections::HashMap::new();
    let mut top: Vec<ObjectId> = Vec::new();
    for (id, o) in doc.objects() {
        match o.parent.filter(|p| doc.object(*p).is_some()) {
            Some(p) => kids.entry(p).or_default().push(id),
            None => top.push(id),
        }
    }
    let mut seen: std::collections::HashSet<ObjectId> = std::collections::HashSet::new();
    let mut out: Vec<(ObjectId, usize)> = Vec::new();
    let mut stack: Vec<(ObjectId, usize)> = top.into_iter().rev().map(|r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        out.push((id, depth));
        if !collapsed.contains(&id) {
            if let Some(c) = kids.get(&id) {
                stack.extend(c.iter().rev().map(|c| (*c, depth + 1)));
            }
        }
    }
    out
}

/// Whether making `parent` the parent of `id` would be accepted (not itself, not below itself, both exist):
/// what an outliner drag asks before it shows a drop target.
pub fn can_parent(doc: &Document, id: ObjectId, parent: Option<ObjectId>) -> bool {
    if doc.object(id).is_none() {
        return false;
    }
    match parent {
        None => true,
        Some(p) => p != id && doc.object(p).is_some() && !descendants(doc, id).contains(&p),
    }
}
