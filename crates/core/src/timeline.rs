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

use crate::document::Transform;
use crate::edit::EditSession;
use crate::ids::ObjectId;
use crate::ops::{Op, OpError, SetTransforms};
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
    /// A [`Timeline::begin`] group is open: the project revision when it started. The newest step in
    /// `undo` is the one it belongs to. Closed lazily, see [`Timeline::seal`].
    open: Option<u64>,
    /// How many of the oldest steps the limit has dropped so far (see [`Timeline::position`]).
    dropped: usize,
    /// How many new steps have been pushed (undo / redo do not count; see [`Timeline::pushed`]).
    pushed: usize,
}

impl<S> Timeline<S> {
    /// `limit` is the most steps kept (the oldest fall off).
    pub fn new(limit: usize) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), limit: limit.max(1), open: None, dropped: 0, pushed: 0 }
    }

    fn push_step(&mut self, project: &mut Project, snap: Option<S>, mesh: bool) {
        self.pushed += 1;
        self.undo.push(Step { snap, mesh });
        self.trim(project);
        self.redo.clear();
    }

    /// Drop steps past the limit, together with the project history that belonged to them.
    fn trim(&mut self, project: &mut Project) {
        while self.undo.len() > self.limit {
            if self.undo.remove(0).mesh {
                project.forget_oldest_undo();
            }
            self.dropped += 1;
        }
    }

    /// A step that changes app state only. Call it BEFORE the change with the state as it is now.
    /// (Closes an open [`Timeline::begin`] group first, so steps stay in the order they happened.)
    pub fn push(&mut self, project: &mut Project, before: S) {
        self.seal(project);
        self.push_step(project, Some(before), false);
    }

    /// Start an undoable change whose document ops come later and often (an object drag, a slider):
    /// `before` is the app state from now. The ops are sent with [`Timeline::live`] as often as
    /// needed and ALL of them are one step, which closes by itself ([`Timeline::seal`]) when the next
    /// step starts or an undo / redo asks. A group that never received an op is a step for the app
    /// state only. [`Timeline::cancel_open`] takes it back (Esc).
    pub fn begin(&mut self, project: &mut Project, label: &str, before: S) {
        self.seal(project);
        project.begin_group(label);
        self.open = Some(project.revision());
        self.push_step(project, Some(before), false);
    }

    /// Run a document op inside the open [`Timeline::begin`] group (it joins that step). With no
    /// group open the op is its own step, so a forgotten `begin` loses nothing.
    pub fn live(&mut self, project: &mut Project, op: Box<dyn Op>) -> Result<(), OpError> {
        if self.open.is_some() {
            project.execute_boxed("", op)
        } else {
            self.execute(project, "Change", op, None)
        }
    }

    /// [`Timeline::live`] for the transforms of many objects at once (a G drag): one document change per call, and
    /// inside the open group only the first transform of each object is kept for undo (`Project::set_transforms_live`).
    pub fn live_transforms(&mut self, project: &mut Project, items: Vec<(ObjectId, Transform)>) -> Result<(), OpError> {
        if self.open.is_some() {
            project.set_transforms_live(items)
        } else {
            self.execute(project, "Change", Box::new(SetTransforms { items }), None)
        }
    }

    /// Close the open group, if any: its ops become one project undo step, and the timeline step made
    /// by [`Timeline::begin`] becomes a document step too when any op ran. Every method that adds,
    /// undoes or redoes a step calls this first; the app never has to.
    pub fn seal(&mut self, project: &mut Project) {
        let Some(rev) = self.open.take() else { return };
        project.end_group();
        if project.revision() != rev {
            if let Some(step) = self.undo.last_mut() {
                step.mesh = true;
            }
        }
    }

    /// Commit the working copy INTO the open [`Timeline::begin`] group, so app state, object ops and the
    /// mesh are one step (opening a scene, loading the world). Plain [`Timeline::commit`] closes the
    /// group first and makes its own step, which is what a mesh tool after a drag wants. With no group
    /// open this is an error of the caller: the edit is committed as a step of its own.
    pub fn commit_joined(&mut self, ed: &mut EditSession, project: &mut Project, label: &str) -> Result<bool, OpError> {
        if self.open.is_none() {
            debug_assert!(false, "commit_joined without begin");
            return self.commit(ed, project, label, None);
        }
        ed.commit(project, label).inspect_err(|_| ed.discard(project))
    }

    /// Take back the open group (Esc during a drag): the ops are undone, the step is dropped, and the
    /// app state it recorded is returned so the caller can restore it. `None`: no group is open.
    pub fn cancel_open(&mut self, project: &mut Project) -> Option<S> {
        self.open.take()?;
        project.cancel_group();
        self.undo.pop().and_then(|s| s.snap)
    }

    /// Commit the session's working copy as ONE document step (see [`EditSession::commit`]). `before`
    /// is the app state from before the action when the action changed that too (loading a world,
    /// opening a scene); the mesh and the app state then undo together. Returns whether the mesh
    /// changed. An unchanged mesh with no `before` makes no step at all. On error the working copy is
    /// thrown away (the document refused it), the app state step is still recorded, and nothing of
    /// the mesh is.
    pub fn commit(&mut self, ed: &mut EditSession, project: &mut Project, label: &str, before: Option<S>) -> Result<bool, OpError> {
        self.commit_with(ed, project, label, before, EditSession::commit)
    }

    /// [`Timeline::commit`] for a tool that only moved points (a sculpt stroke), through
    /// [`EditSession::commit_positions`]: the same step, without converting the whole mesh on release.
    pub fn commit_positions(&mut self, ed: &mut EditSession, project: &mut Project, label: &str) -> Result<bool, OpError> {
        self.commit_with(ed, project, label, None, EditSession::commit_positions)
    }

    fn commit_with(
        &mut self,
        ed: &mut EditSession,
        project: &mut Project,
        label: &str,
        before: Option<S>,
        commit: fn(&mut EditSession, &mut Project, &str) -> Result<bool, OpError>,
    ) -> Result<bool, OpError> {
        self.seal(project);
        match commit(ed, project, label) {
            Ok(changed) => {
                if changed || before.is_some() {
                    self.push_step(project, before, changed);
                }
                Ok(changed)
            }
            Err(e) => {
                ed.discard(project);
                if before.is_some() {
                    self.push_step(project, before, false);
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
        self.seal(project);
        project.execute_boxed(label, op)?;
        self.push_step(project, before, true);
        Ok(())
    }

    /// Drop the newest step without undoing it (the action it announced was cancelled and the caller
    /// has put its own state back, e.g. Esc during an object move). Only for a step made by
    /// [`Timeline::push`].
    pub fn cancel_last(&mut self, project: &mut Project) {
        self.seal(project);
        let step = self.undo.pop();
        debug_assert!(step.is_none_or(|s| !s.mesh), "cancel_last on a step that holds a document edit");
    }

    /// Undo the newest step. `now` gives the app state as it is now (asked only when the step recorded
    /// app state, to be able to redo). `None`: nothing to undo.
    pub fn undo(&mut self, project: &mut Project, ed: &mut EditSession, now: impl FnOnce() -> S) -> Option<Moved<S>> {
        self.seal(project);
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
        self.seal(project);
        let step = self.redo.pop()?;
        let current = step.snap.is_some().then(now);
        let mesh = step.mesh && project.redo();
        debug_assert_eq!(mesh, step.mesh, "timeline and project history are out of step");
        if mesh {
            ed.refresh(project);
        }
        self.undo.push(Step { snap: current, mesh });
        self.trim(project);
        Some(Moved { restore: step.snap, mesh })
    }

    /// Forget every step (a new scene). The caller replaces or clears the project's history too.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
        self.dropped = 0;
        self.pushed = 0;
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

    /// How many new steps were pushed since the last `clear`. Undo and redo leave it alone, so a value that changed means
    /// a new step ended the redo chain.
    pub fn pushed(&self) -> usize {
        self.pushed
    }

    /// Where the newest step sits in the whole history: `len()` plus the steps the limit has dropped. Unlike `len()` it still
    /// grows once the limit is reached, so it can mark "the state after step N" for things kept outside the timeline.
    pub fn position(&self) -> usize {
        self.dropped + self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }
}
