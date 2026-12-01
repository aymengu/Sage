//! The **Test** button: loads a big procedural world (`forge_geometry::test_world`) as the editable
//! object and switches the patch surface on, to show what the patch tool can do. The cage is only
//! 1536 quads, but zooming in keeps adding detail (the stats show the polygon count at full detail).
//!
//! Exploring: **W / S** move forward / back, **A / D** strafe, **E / Q** up / down (hold **Shift** to
//! go faster), mouse wheel zooms (up to 5000x here instead of 80x), middle-drag orbits, Shift +
//! middle-drag pans. The keys only work in Object Mode; Tab into Edit Mode to sculpt the world.

use crate::prelude::*;
use forge_geometry::test_world;

/// Quads per side of each cube face (6 * 16 * 16 = 1536 patches).
const WORLD_N: usize = 16;
/// Half-width of the world in world units (the default cube is 2 wide).
const WORLD_HALF: f32 = 60.0;
/// How far the flat base lies below the ground plane.
const WORLD_DEPTH: f32 = 6.0;
/// Deepest zoom in the test world (the normal limit is 80x).
const WORLD_ZOOM_MAX: f32 = 5000.0;

impl Blender {
    pub(crate) fn zoom_max(&self) -> f32 {
        if self.world { WORLD_ZOOM_MAX } else { 80.0 }
    }

    /// Turns the editable object into the test world and shows it as patch surface. Undoable.
    pub(crate) fn load_test_world(&mut self) {
        let mesh = test_world(WORLD_N, WORLD_HALF, WORLD_DEPTH);
        let cv: Vec<V3> = mesh.positions().iter().map(|p| [p.x, p.y, p.z]).collect();
        let cf: Vec<Vec<usize>> = mesh.iter_faces().map(|f| f.iter().map(|i| *i as usize).collect()).collect();
        self.push_undo();
        self.redo.clear();
        self.pos[1] = [0.0; 3];
        self.rot = [0.0; 3];
        self.scl = [1.0; 3];
        self.hidden[1] = false;
        self.deleted[1] = false;
        self.sel = Some(1);
        self.edit = false;
        self.sculpt = false;
        self.modal = None;
        self.evs = vec![false; cv.len()];
        self.cv = cv;
        self.cf = cf;
        self.cc.clear();
        self.world = true;
        self.gpu.clear_for_world();
        // A wide three-quarter view of the whole island.
        self.view = View { yaw: 40.0 * D2R, pit: 28.0 * D2R, dist: 175.0, t: [0.0, 0.0, 2.0], shading: 1, ..View::new() };
        if !self.gpu.patch_on {
            self.toggle_patch_surface();
        }
        self.say("Test world: WASD move, E/Q up/down, Shift fast, wheel zoom");
    }

    /// Fly keys for the test world; returns whether the key was one of them.
    pub(crate) fn fly_key(&mut self, k: &str, fast: bool) -> bool {
        let b = basis(self.view.yaw, self.view.pit);
        // Steps follow the zoom, so close to the ground a key press moves a small distance.
        let step = self.view.dist / self.view.zoom * if fast { 0.2 } else { 0.05 };
        let (dir, sign) = match k {
            "w" => (b.f, 1.0),
            "s" => (b.f, -1.0),
            "d" => (b.r, 1.0),
            "a" => (b.r, -1.0),
            "e" => ([0.0, 0.0, 1.0], 1.0),
            "q" => ([0.0, 0.0, 1.0], -1.0),
            _ => return false,
        };
        self.view.cam = false;
        self.view.ortho = false;
        for i in 0..3 {
            self.view.t[i] += dir[i] * sign * step;
        }
        true
    }
}
