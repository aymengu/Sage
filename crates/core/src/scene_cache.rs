//! A cache of the evaluated scene, keyed by exactly what it depends on: which project, its
//! revision, and the frame. The renderer, picking and the GPU path ask it each frame; it only
//! re-evaluates when one of the three changed (an edit, undo / redo, a different project, a new
//! frame). Playing therefore costs one evaluation per frame and an idle viewport costs none.

use crate::eval::{EvaluatedObject, evaluate_scene_at};
use crate::project::Project;

#[derive(Default)]
pub struct SceneCache {
    key: Option<(u64, u64, i32)>,
    scene: Vec<EvaluatedObject>,
    builds: u64,
}

impl SceneCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The visible objects at `frame`, evaluated; rebuilt only if project, revision or frame changed.
    pub fn get(&mut self, project: &Project, frame: i32) -> &[EvaluatedObject] {
        let key = (project.uid(), project.revision(), frame);
        if self.key != Some(key) {
            self.scene = evaluate_scene_at(project.doc(), frame);
            self.key = Some(key);
            self.builds += 1;
        }
        &self.scene
    }

    /// Forget the cached scene (the next `get` rebuilds).
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// How many times the scene was actually evaluated (for tests and the stats line).
    pub fn builds(&self) -> u64 {
        self.builds
    }
}
