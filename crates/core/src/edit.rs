//! Edit-mode session: the working copy of one mesh object while it is being edited.
//!
//! Blender calls this the edit-mesh. Interactive tools (a drag, a sculpt stroke, a modal G / R / S)
//! change [`EditSession::mesh`] many times per second; nothing touches the document until
//! [`EditSession::commit`], which makes the whole interaction ONE undo step through
//! [`Project::edit_mesh`]. The document stays the single source of truth and the only place history
//! lives (README rule 1); the session is UI-side state that is cheap to throw away and rebuild.
//!
//! **Selection belongs to the session, not the document**, but it follows undo: each committed step
//! remembers the selection from before and after it, keyed by the mesh state it was made on (the
//! mesh `Arc`, which undo hands back unchanged), so Ctrl Z returns the selection the step started
//! with even when the step changed the topology.

use crate::ids::ObjectId;
use crate::ops::OpError;
use crate::project::Project;
use forge_geometry::{EditMesh, Mesh, SelectMode, Selection};
use std::sync::Arc;

/// Most remembered selections; the oldest fall off (they pin their mesh `Arc` alive).
const MAX_MARKS: usize = 64;

struct Mark {
    mesh: Arc<Mesh>,
    select: Selection,
    mode: SelectMode,
}

pub struct EditSession {
    object: Option<ObjectId>,
    /// The mesh of the document the working copy was last synced with (`None` when detached).
    base: Option<Arc<Mesh>>,
    /// The working copy. Tools mutate this freely.
    pub mesh: EditMesh,
    pub select: Selection,
    pub mode: SelectMode,
    /// Selection as it was when the current tool started (see [`EditSession::checkpoint`]).
    before: Option<(Selection, SelectMode)>,
    marks: Vec<Mark>,
}

impl EditSession {
    /// A session that is not tied to a document yet (the app uses this until its mesh is a
    /// document object). It can be edited, but [`EditSession::commit`] refuses.
    pub fn detached(mesh: EditMesh) -> Self {
        let n = mesh.pos.len();
        Self { object: None, base: None, mesh, select: Selection::none(n), mode: SelectMode::Vertex, before: None, marks: Vec::new() }
    }

    /// Start editing a mesh object of the document.
    pub fn open(project: &Project, object: ObjectId) -> Result<Self, OpError> {
        let base = project.doc().mesh(project.mesh_id_of(object)?).ok_or(OpError::NotAMesh(object))?.clone();
        let mesh = EditMesh::from_mesh(&base);
        let n = mesh.pos.len();
        Ok(Self { object: Some(object), base: Some(base), mesh, select: Selection::none(n), mode: SelectMode::Vertex, before: None, marks: Vec::new() })
    }

    pub fn object(&self) -> Option<ObjectId> {
        self.object
    }

    /// Call when a tool starts (before it changes anything): remembers the selection the tool began
    /// with, so undoing the tool's step brings it back.
    pub fn checkpoint(&mut self) {
        self.before = Some((self.select.clone(), self.mode));
    }

    /// The object is still in the document as a mesh. When it is not (undo of the step that added
    /// it, a delete) there is nothing to edit any more: the UI should leave edit mode.
    pub fn exists(&self, project: &Project) -> bool {
        self.document_mesh(project).is_some() || self.object.is_none()
    }

    /// The working copy differs from the document.
    pub fn is_dirty(&self, project: &Project) -> bool {
        self.document_mesh(project).is_some_and(|m| EditMesh::from_mesh(&m) != self.mesh)
    }

    /// The document's mesh is no longer the one the working copy was taken from (undo, redo or
    /// another change happened). Call [`EditSession::refresh`] to follow it.
    pub fn is_stale(&self, project: &Project) -> bool {
        match (&self.base, self.document_mesh(project)) {
            (Some(base), Some(now)) => !Arc::ptr_eq(base, &now),
            _ => false,
        }
    }

    /// Make the document's current state this session's working copy (after undo / redo). The
    /// selection comes back as it was on that mesh state when known; otherwise it is kept for as long
    /// as the vertex count still fits and cleared when it does not.
    pub fn refresh(&mut self, project: &Project) {
        let Some(now) = self.document_mesh(project) else { return };
        self.mesh = EditMesh::from_mesh(&now);
        match self.marks.iter().rev().find(|m| Arc::ptr_eq(&m.mesh, &now)) {
            Some(m) => (self.select, self.mode) = (m.select.clone(), m.mode),
            None => self.select = self.clamped_selection(),
        }
        self.base = Some(now);
        self.before = None;
    }

    /// Throw the uncommitted changes away (Esc during a tool): the working copy returns to the
    /// document and the selection to what the tool started with.
    pub fn discard(&mut self, project: &Project) {
        let Some(base) = self.document_mesh(project) else { return };
        self.mesh = EditMesh::from_mesh(&base);
        self.base = Some(base);
        if let Some((s, m)) = self.before.take() {
            (self.select, self.mode) = (s, m);
        }
        self.select = self.clamped_selection();
    }

    /// Write the working copy into the document as ONE undo step labelled `label`. Returns whether
    /// anything changed (an unchanged working copy makes no step). On error nothing changed.
    pub fn commit(&mut self, project: &mut Project, label: &str) -> Result<bool, OpError> {
        let object = self.object.ok_or_else(|| OpError::EditRefused("this edit session is not attached to a document object".into()))?;
        let old = self.document_mesh(project);
        let (rev, working) = (project.revision(), self.mesh.clone());
        project.edit_mesh(object, label, |m| {
            *m = working;
            Ok(())
        })?;
        let changed = project.revision() != rev;
        Ok(self.after_commit(project, old, changed))
    }

    /// [`EditSession::commit`] for a tool that only MOVED points (a sculpt stroke): the same one undo step, but only
    /// the positions are written ([`Project::set_mesh_positions`]), so a stroke on a big mesh does not clone the
    /// working copy, rebuild every face or compare the whole mesh on release. The caller promises that faces, creases
    /// and loose edges are as the document has them; when the session is stale or the counts do not match, this
    /// falls back to the full commit.
    pub fn commit_positions(&mut self, project: &mut Project, label: &str) -> Result<bool, OpError> {
        let object = self.object.ok_or_else(|| OpError::EditRefused("this edit session is not attached to a document object".into()))?;
        let old = self.document_mesh(project);
        let fits = match (&old, &self.base) {
            (Some(m), Some(b)) => {
                Arc::ptr_eq(m, b)
                    && m.point_count() == self.mesh.pos.len()
                    && m.face_count() == self.mesh.faces.len()
                    && m.creases().len() == self.mesh.creases.len()
                    && m.loose_edges().len() == self.mesh.loose.len()
            }
            _ => false,
        };
        if !fits {
            return self.commit(project, label);
        }
        debug_assert!(old.as_ref().is_some_and(|m| m.iter_faces().zip(&self.mesh.faces).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| *x as usize == *y))), "commit_positions with changed faces");
        let changed = project.set_mesh_positions(object, label, &self.mesh.pos)?;
        Ok(self.after_commit(project, old, changed))
    }

    /// Selection marks and the new base after a commit; returns `changed`.
    fn after_commit(&mut self, project: &Project, old: Option<Arc<Mesh>>, changed: bool) -> bool {
        let (Some(old), Some(new)) = (old, self.document_mesh(project)) else { return false };
        if changed {
            let before = self.before.take().unwrap_or_else(|| (self.select.clone(), self.mode));
            self.remember(old, before.0, before.1);
            self.remember(new.clone(), self.select.clone(), self.mode);
        }
        self.before = None;
        self.base = Some(new);
        changed
    }

    fn document_mesh(&self, project: &Project) -> Option<Arc<Mesh>> {
        let id = project.mesh_id_of(self.object?).ok()?;
        project.doc().mesh(id).cloned()
    }

    fn remember(&mut self, mesh: Arc<Mesh>, select: Selection, mode: SelectMode) {
        self.marks.retain(|m| !Arc::ptr_eq(&m.mesh, &mesh));
        self.marks.push(Mark { mesh, select, mode });
        if self.marks.len() > MAX_MARKS {
            self.marks.remove(0);
        }
    }

    /// The current selection resized to the working copy (vertices that no longer exist drop out).
    fn clamped_selection(&self) -> Selection {
        let mut verts = self.select.verts.clone();
        verts.resize(self.mesh.pos.len(), false);
        Selection::from_verts(&self.mesh, verts)
    }
}
