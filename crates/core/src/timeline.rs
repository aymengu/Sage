//! One undo timeline for an app that is moving onto [`Project`] one piece at a time.
//!
//! While some state still lives outside the document (object transforms, visibility, keyframes: the
//! app's `Snap`), an action can change that state, the document's mesh, or both. Two separate
//! stacks would let Ctrl Z pick the wrong one after an interleaving (move the object, extrude,
//! undo twice). So there is ONE list of steps, each saying what it changed:
//!
//! * `snap`: the app state from before the action (swapped with the current one on undo / redo);
//! * `mesh`: the action also made one undo step in the [`Project`] (a committed edit session), which
//!   undo / redo pops in the same order.
//!
//! The project's own history only ever grows and shrinks together with the `mesh` steps of this
//! list, so the two stay aligned. This type is generic over the app state `S` so the ordering rules
//! are tested headlessly (`tests/timeline.rs`); the app plugs its `Snap` in. When the last piece of
//! state is in the document (README, What next 0b) `snap` disappears and this is just the project.

use crate::edit::EditSession;
use crate::ops::{Op, OpError};
use crate::project::Project;

struct Step<S> {
    snap: Option<S>,
    mesh: bool,
}

/// What an undo or redo asks the caller to do: put `restore` back (when the step recorded app state).
/// The edit session has already followed the document (`mesh` says whether the step changed the
/// document: a mesh edit or an object op, see [`Timeline::execute`]); check
/// [`EditSession::exists`] afterwards.
pub struct Moved<S> {
    pub restore: Option<S>,
    pub mesh: bool,
}

pub struct Timeline<S> {
    undo: Vec<Step<S>>,
    redo: Vec<Step<S>>,
    limit: usize,
}

impl<S> Timeline<S> {
    /// `limit` is the most steps kept (the oldest fall off).
    pub fn new(limit: usize) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), limit: limit.max(1) }
    }

    fn push_step(&mut self, snap: Option<S>, mesh: bool) {
        self.undo.push(Step { snap, mesh });
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// A step that changes app state only. Call it BEFORE the change with the state as it is now.
    pub fn push(&mut self, before: S) {
        self.push_step(Some(before), false);
    }

    /// Commit the session's working copy as ONE document step (see [`EditSession::commit`]). `before`
    /// is the app state from before the action when the action changed that too (loading a world,
    /// opening a scene); the mesh and the app state then undo together. Returns whether the mesh
    /// changed. An unchanged mesh with no `before` makes no step at all. On error the working copy is
    /// thrown away (the document refused it), the app state step is still recorded, and nothing of
    /// the mesh is.
    pub fn commit(&mut self, ed: &mut EditSession, project: &mut Project, label: &str, before: Option<S>) -> Result<bool, OpError> {
        match ed.commit(project, label) {
            Ok(changed) => {
                if changed || before.is_some() {
                    self.push_step(before, changed);
                }
                Ok(changed)
            }
            Err(e) => {
                ed.discard(project);
                if before.is_some() {
                    self.push_step(before, false);
                }
                Err(e)
            }
        }
    }

    /// Run a document op (move, hide, delete, add, select: anything in [`crate::ops`], or a `Batch`
    /// of them) as ONE step on this timeline, in order with the mesh edits and app-state steps.
    /// `before` is the app state from before the action when it changed that too. An op the document
    /// refuses records nothing (the document is left as it was, see `Batch`) and the error is
    /// returned. The step counts as a document step: undo / redo pop `project`'s history for it and
    /// the edit session follows (check [`EditSession::exists`] afterwards: the op may have deleted
    /// the edited object).
    pub fn execute(&mut self, project: &mut Project, label: &str, op: Box<dyn Op>, before: Option<S>) -> Result<(), OpError> {
        project.execute_boxed(label, op)?;
        self.push_step(before, true);
        Ok(())
    }

    /// Drop the newest step without undoing it (the action it announced was cancelled and the caller
    /// has put its own state back, e.g. Esc during an object move). Only for a step made by
    /// [`Timeline::push`].
    pub fn cancel_last(&mut self) {
        let step = self.undo.pop();
        debug_assert!(step.is_none_or(|s| !s.mesh), "cancel_last on a step that holds a document edit");
    }

    /// Undo the newest step. `now` gives the app state as it is now (asked only when the step recorded
    /// app state, to be able to redo). `None`: nothing to undo.
    pub fn undo(&mut self, project: &mut Project, ed: &mut EditSession, now: impl FnOnce() -> S) -> Option<Moved<S>> {
        let step = self.undo.pop()?;
        let current = step.snap.is_some().then(now);
        let mesh = step.mesh && project.undo();
        debug_assert_eq!(mesh, step.mesh, "timeline and project history are out of step");
        if mesh {
            ed.refresh(project);
        }
        self.redo.push(Step { snap: current, mesh });
        Some(Moved { restore: step.snap, mesh })
    }

    /// Redo the step that was undone last. `None`: nothing to redo.
    pub fn redo(&mut self, project: &mut Project, ed: &mut EditSession, now: impl FnOnce() -> S) -> Option<Moved<S>> {
        let step = self.redo.pop()?;
        let current = step.snap.is_some().then(now);
        let mesh = step.mesh && project.redo();
        debug_assert_eq!(mesh, step.mesh, "timeline and project history are out of step");
        if mesh {
            ed.refresh(project);
        }
        self.undo.push(Step { snap: current, mesh });
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        Some(Moved { restore: step.snap, mesh })
    }

    /// Forget every step (a new scene). The caller replaces or clears the project's history too.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn len(&self) -> usize {
        self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }
}
