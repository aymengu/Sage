use crate::animation::Animation;
use crate::document::{Document, Object, ObjectKind, Transform};
use crate::ids::{MeshId, ObjectId};
use forge_geometry::glam::Vec3;
use forge_geometry::{Mesh, MeshError};
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpError {
    MissingObject(ObjectId),
    MissingMesh(MeshId),
    DuplicateObject(ObjectId),
    DuplicateMesh(MeshId),
    HasChildren(ObjectId),
    /// Making this the parent would put the object under itself (directly or through its children).
    WouldCycle(ObjectId),
    /// Reparenting while keeping the world position would need a skew (a rotated child under a
    /// non-uniformly scaled parent), which a translation / rotation / scale transform cannot hold.
    CannotKeepWorld(ObjectId),
    /// The object exists but is not a mesh (a camera, a light, an empty).
    NotAMesh(ObjectId),
    /// A modeling tool declined the edit (nothing selected, an edge it cannot bevel, ...).
    EditRefused(String),
    /// The edit produced a mesh that cannot be stored; the document is unchanged.
    InvalidMesh(MeshError),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingObject(i) => write!(f, "object {} does not exist", i.0),
            Self::MissingMesh(i) => write!(f, "mesh {} does not exist", i.0),
            Self::DuplicateObject(i) => write!(f, "object {} already exists", i.0),
            Self::DuplicateMesh(i) => write!(f, "mesh {} already exists", i.0),
            Self::HasChildren(i) => write!(f, "object {} still has children", i.0),
            Self::WouldCycle(i) => write!(f, "object {} cannot be its own ancestor", i.0),
            Self::CannotKeepWorld(i) => write!(f, "object {} cannot keep its place under that parent (it would need a skew)", i.0),
            Self::NotAMesh(i) => write!(f, "object {} is not a mesh", i.0),
            Self::EditRefused(why) => write!(f, "{why}"),
            Self::InvalidMesh(e) => write!(f, "the edit made an invalid mesh: {e}"),
        }
    }
}
impl std::error::Error for OpError {}

/// A change to the document. `apply` performs it and **returns the op that
/// undoes it**. Undo and redo are the same mechanism: applying an inverse
/// yields the inverse of the inverse. Nothing else to write per feature.
pub trait Op: fmt::Debug + Send + Sync {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError>;
}

// ───────────────────────── composite ─────────────────────────

/// Several ops applied as one atomic step. If any op fails, the ones already
/// applied are rolled back and the document is left untouched.
#[derive(Debug)]
pub struct Batch {
    pub ops: Vec<Box<dyn Op>>,
}

impl Batch {
    pub fn new(ops: Vec<Box<dyn Op>>) -> Self {
        Self { ops }
    }
}

impl Op for Batch {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        let mut inverses: Vec<Box<dyn Op>> = Vec::with_capacity(self.ops.len());
        for op in &self.ops {
            match op.apply(doc) {
                Ok(inv) => inverses.push(inv),
                Err(e) => {
                    for inv in inverses.iter().rev() {
                        let _ = inv.apply(doc);
                    }
                    return Err(e);
                }
            }
        }
        inverses.reverse();
        Ok(Box::new(Batch { ops: inverses }))
    }
}

// ───────────────────────── objects ─────────────────────────

#[derive(Debug)]
pub struct AddObject {
    pub id: ObjectId,
    pub object: Object,
}

impl Op for AddObject {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.object(self.id).is_some() {
            return Err(OpError::DuplicateObject(self.id));
        }
        if let ObjectKind::Mesh(m) = &self.object.kind {
            if doc.mesh(*m).is_none() {
                return Err(OpError::MissingMesh(*m));
            }
        }
        if let Some(p) = self.object.parent {
            if doc.object(p).is_none() {
                return Err(OpError::MissingObject(p));
            }
        }
        doc.insert_object(self.id, self.object.clone());
        Ok(Box::new(RemoveObject { id: self.id }))
    }
}

#[derive(Debug)]
pub struct RemoveObject {
    pub id: ObjectId,
}

impl Op for RemoveObject {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.object(self.id).is_none() {
            return Err(OpError::MissingObject(self.id));
        }
        if doc.has_children(self.id) {
            return Err(OpError::HasChildren(self.id));
        }
        let animation = doc.set_animation(self.id, None);
        let object = doc.remove_object(self.id).expect("checked above");
        // Undo = put the object back under the same id, its keys with it, then restore selection. The selection is
        // only copied (and written) when this object is in it: copying it for every removal made removing K copies
        // of a K-object selection take K * K steps.
        let mut undo: Vec<Box<dyn Op>> = vec![Box::new(AddObject { id: self.id, object })];
        if animation.is_some() {
            undo.push(Box::new(SetAnimation { id: self.id, animation }));
        }
        if doc.selection().contains(&self.id) {
            let old_sel = doc.selection().to_vec();
            doc.set_selection(old_sel.iter().copied().filter(|s| *s != self.id).collect());
            undo.push(Box::new(SetSelection { ids: old_sel }));
        }
        Ok(Box::new(Batch::new(undo)))
    }
}

#[derive(Debug)]
pub struct SetTransform {
    pub id: ObjectId,
    pub transform: Transform,
}

impl Op for SetTransform {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        let o = doc.object_mut(self.id).ok_or(OpError::MissingObject(self.id))?;
        let old = std::mem::replace(&mut o.transform, self.transform);
        Ok(Box::new(SetTransform { id: self.id, transform: old }))
    }
}

/// Set the transform of many objects as ONE op (a G drag over K objects used to run K `SetTransform`s per mouse
/// event). All or nothing: a missing object refuses the whole op with nothing changed. The inverse holds the old
/// transforms.
#[derive(Debug)]
pub struct SetTransforms {
    pub items: Vec<(ObjectId, Transform)>,
}

impl SetTransforms {
    /// Apply and return what each object had before (in the order of `items`), without boxing an inverse.
    pub(crate) fn apply_old(&self, doc: &mut Document) -> Result<Vec<(ObjectId, Transform)>, OpError> {
        let mut old: Vec<(ObjectId, Transform)> = Vec::with_capacity(self.items.len());
        for (id, t) in &self.items {
            match doc.object_mut(*id) {
                Some(o) => old.push((*id, std::mem::replace(&mut o.transform, *t))),
                None => {
                    let missing = *id;
                    for (id, t) in old.iter().rev() {
                        if let Some(o) = doc.object_mut(*id) {
                            o.transform = *t;
                        }
                    }
                    return Err(OpError::MissingObject(missing));
                }
            }
        }
        Ok(old)
    }
}

impl Op for SetTransforms {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        Ok(Box::new(SetTransforms { items: self.apply_old(doc)? }))
    }
}

#[derive(Debug)]
pub struct SetVisible {
    pub id: ObjectId,
    pub visible: bool,
}

impl Op for SetVisible {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        let o = doc.object_mut(self.id).ok_or(OpError::MissingObject(self.id))?;
        let old = std::mem::replace(&mut o.visible, self.visible);
        Ok(Box::new(SetVisible { id: self.id, visible: old }))
    }
}

/// Put an object under another one (`None` = at the top). Refused, with nothing changed, when the object
/// or the new parent does not exist or when the new parent is the object itself or one of its
/// descendants. The local transform is kept as it is (the object moves with its new parent, as
/// `Object::parent` means today). The inverse restores the old parent.
#[derive(Debug)]
pub struct SetParent {
    pub id: ObjectId,
    pub parent: Option<ObjectId>,
}

impl Op for SetParent {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.object(self.id).is_none() {
            return Err(OpError::MissingObject(self.id));
        }
        if let Some(p) = self.parent {
            if doc.object(p).is_none() {
                return Err(OpError::MissingObject(p));
            }
            // Walk up from the new parent: meeting `id` on the way means a cycle.
            let mut at = Some(p);
            let mut steps = 0usize;
            while let Some(cur) = at {
                if cur == self.id {
                    return Err(OpError::WouldCycle(self.id));
                }
                steps += 1;
                if steps > doc.objects().count() {
                    return Err(OpError::WouldCycle(self.id)); // already-broken hierarchy: refuse
                }
                at = doc.object(cur).and_then(|o| o.parent);
            }
        }
        let old = doc.set_parent(self.id, self.parent).ok_or(OpError::MissingObject(self.id))?;
        Ok(Box::new(SetParent { id: self.id, parent: old }))
    }
}

#[derive(Debug)]
pub struct SetName {
    pub id: ObjectId,
    pub name: String,
}

impl Op for SetName {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        let o = doc.object_mut(self.id).ok_or(OpError::MissingObject(self.id))?;
        let old = std::mem::replace(&mut o.name, self.name.clone());
        Ok(Box::new(SetName { id: self.id, name: old }))
    }
}

#[derive(Debug)]
pub struct SetSelection {
    pub ids: Vec<ObjectId>,
}

impl Op for SetSelection {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if let Some(missing) = self.ids.iter().find(|i| doc.object(**i).is_none()) {
            return Err(OpError::MissingObject(*missing));
        }
        let old = doc.selection().to_vec();
        doc.set_selection(self.ids.clone());
        Ok(Box::new(SetSelection { ids: old }))
    }
}

// ───────────────────────── mesh data ─────────────────────────

#[derive(Debug)]
pub struct AddMesh {
    pub id: MeshId,
    pub mesh: Arc<Mesh>,
}

impl Op for AddMesh {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.mesh(self.id).is_some() {
            return Err(OpError::DuplicateMesh(self.id));
        }
        doc.insert_mesh(self.id, self.mesh.clone());
        Ok(Box::new(RemoveMesh { id: self.id }))
    }
}

#[derive(Debug)]
pub struct RemoveMesh {
    pub id: MeshId,
}

impl Op for RemoveMesh {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        let mesh = doc.remove_mesh(self.id).ok_or(OpError::MissingMesh(self.id))?;
        Ok(Box::new(AddMesh { id: self.id, mesh }))
    }
}

/// Replace a mesh's data. Meshes are `Arc`ed, so the inverse just holds the
/// old pointer: a whole-mesh undo step costs no copy. A sculpt stroke should
/// eventually use a chunk-delta op instead (store only the touched vertices),
/// but this is correct and cheap enough to start with.
#[derive(Debug)]
pub struct SetMesh {
    pub id: MeshId,
    pub mesh: Arc<Mesh>,
}

impl Op for SetMesh {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.mesh(self.id).is_none() {
            return Err(OpError::MissingMesh(self.id));
        }
        let old = doc.insert_mesh(self.id, self.mesh.clone()).expect("checked above");
        Ok(Box::new(SetMesh { id: self.id, mesh: old }))
    }
}

// ───────────────────────── animation ─────────────────────────

/// Set (`Some`) or remove (`None`) the position key of an object at a frame.
#[derive(Debug)]
pub struct SetKey {
    pub id: ObjectId,
    pub frame: i32,
    pub value: Option<Vec3>,
}

impl Op for SetKey {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.object(self.id).is_none() {
            return Err(OpError::MissingObject(self.id));
        }
        let old = doc.set_position_key(self.id, self.frame, self.value);
        Ok(Box::new(SetKey { id: self.id, frame: self.frame, value: old }))
    }
}

/// Replace all the keys of an object (`None`: no keys). Used to put keys back, and for bulk edits.
#[derive(Debug)]
pub struct SetAnimation {
    pub id: ObjectId,
    pub animation: Option<Animation>,
}

impl Op for SetAnimation {
    fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError> {
        if doc.object(self.id).is_none() {
            return Err(OpError::MissingObject(self.id));
        }
        let old = doc.set_animation(self.id, self.animation.clone());
        Ok(Box::new(SetAnimation { id: self.id, animation: old }))
    }
}
