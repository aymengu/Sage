//! The **Test** button: an endless world (`forge_geometry::endless`) shown as GPU patch surface, which
//! you walk around in. Only a window of it (4800 quads) exists at a time; it is re-centred on you every
//! few steps, by whole cells, so you can go as far as you like and the patch surface still adds detail
//! as you look closer (the stats show the polygon count at full detail, up to sextillions).
//!
//! Keys (the letters are what your layout types, so an AZERTY keyboard works): **Z Q S D** move
//! (**W A S D** work too), **Space** jumps, **Shift** runs, **F** switches between walking and flying
//! (flying: **Space / E** up, **C** down), the arrow keys look around, middle-drag looks too, the wheel
//! zooms (up to 5000x). Gravity, jumping and collision use the same surface that is drawn
//! (`forge_geometry::surface_height`). Keys only work in Object Mode; Tab into Edit Mode to edit the window.

use crate::prelude::*;
use forge_geometry::glam::Vec3;
use forge_geometry::{surface_height, window_faces, window_points, WalkInput, Walker, WORLD_CELL};

/// Deepest zoom in the test world (the normal limit is 80x).
const WORLD_ZOOM_MAX: f32 = 5000.0;
/// Height of the eyes above the feet.
const EYE: f32 = 1.7;
/// The camera sits this far behind the eyes (the orbit distance; it also tells the patch LOD where you look).
const CAM_BACK: f32 = 0.3;
/// Starting zoom: about 72 degrees across. Anything much narrower puts the horizon above the top of the view
/// (the camera starts pitched 8 degrees down), so only the ground at your feet shows.
const WORLD_ZOOM_START: f32 = 0.5;
/// The window is re-centred when the player is this far from its middle on either axis.
const RECENTER: f32 = 8.0 * WORLD_CELL;
/// How fast the arrow keys turn the view, radians per second.
const LOOK_RATE: f32 = 1.6;

/// Everything about the player and the window that is not in the mesh itself.
pub(crate) struct WorldState {
    /// Lattice cell (in `WORLD_CELL` units) at the window's middle.
    origin: [i64; 2],
    /// Heights of the window's top grid, for walking.
    heights: Vec<f32>,
    walker: Walker,
    /// Keys held right now (as typed: `z`, `space`, `left`, ...).
    keys: HashSet<String>,
    run: bool,
    /// The camera from before the world was entered; leaving it (undo, open) goes back there.
    pub(crate) view_before: Option<View>,
}

impl WorldState {
    pub(crate) fn keys_clear(&mut self) {
        self.keys.clear();
    }

    pub(crate) fn new() -> Self {
        Self { origin: [0, 0], heights: vec![], walker: Walker::new(Vec3::ZERO), keys: HashSet::new(), run: false, view_before: None }
    }
}

impl Blender {
    pub(crate) fn zoom_max(&self) -> f32 {
        if self.world() { WORLD_ZOOM_MAX } else { 80.0 }
    }

    /// Turns the editable object into the endless world's window and shows it as patch surface. Undoable.
    pub(crate) fn load_test_world(&mut self) {
        let (points, heights) = window_points([0, 0]);
        let cv: Vec<V3> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cf: Vec<Vec<usize>> = window_faces().iter().map(|f| f.iter().map(|i| *i as usize).collect()).collect();
        // Loading again from inside the world keeps the camera from before the first load.
        let view_before = if self.world() { self.wld.view_before.take() } else { Some(self.view.clone()) };
        let before = self.snapshot();
        self.ed.checkpoint();
        // Transform, app state and mesh are ONE undo step (`commit_joined` below).
        self.tl.begin(&mut self.proj, "Test world", before);
        // The cube may have been deleted: it gets a new object first (same step).
        self.live_add(self.mesh_slot);
        self.live_xf(self.mesh_slot, Some([0.0; 3]), Some([0.0; 3]), Some([1.0; 3]));
        self.live_show(1);
        self.live_role(self.mesh_slot, ObjectRole::EndlessWorld);
        self.sel = Some(self.mesh_slot);
        self.edit = false;
        self.sculpt = false;
        self.modal = None;
        self.ed.select = Selection::none(cv.len());
        self.ed.mesh.pos = cv;
        self.ed.mesh.faces = cf;
        self.ed.mesh.creases.clear();
        self.ed.mesh.loose.clear();
        // The mesh and the world role (a document op in the same group) undo together. Walking only re-centres the working copy
        // (see `world_step`): that is session state and is never committed.
        if let Err(e) = self.tl.commit_joined(&mut self.ed, &mut self.proj, "Test world") {
            self.say(format!("Test world: {e}"));
        }
        self.gpu.clear_for_world();
        // Start a little above the ground so the first thing you see is gravity.
        let ground = surface_height(&heights, 0.0, 0.0).unwrap_or(0.0);
        self.wld = WorldState { origin: [0, 0], heights, walker: Walker::new(Vec3::new(0.0, 0.0, ground + 6.0)), keys: HashSet::new(), run: false, view_before };
        self.view = View { yaw: 40.0 * D2R, pit: 8.0 * D2R, dist: CAM_BACK, zoom: WORLD_ZOOM_START, ..View::new() };
        self.sync_walk_view();
        if !self.gpu.patch_on {
            self.toggle_patch_surface();
        }
        self.say("Endless world: Z Q S D move, Space jump, Shift run, F fly, arrows look");
    }

    /// The camera follows the player's eyes.
    fn sync_walk_view(&mut self) {
        let p = self.wld.walker.pos;
        self.view.t = [p.x, p.y, p.z + EYE];
        self.view.dist = CAM_BACK;
        self.view.cam = false;
        self.view.ortho = false;
    }

    /// A key went down in the world. Returns whether the world used it (movement, jump, look, fly toggle).
    pub(crate) fn world_key(&mut self, k: &str, shift: bool, repeat: bool) -> bool {
        let flying = self.wld.walker.flying;
        let used = match k {
            "z" | "w" | "q" | "a" | "s" | "d" | "space" | "left" | "right" | "up" | "down" | "f" => true,
            "e" | "c" => flying,
            _ => false,
        };
        if !used {
            return false;
        }
        self.wld.run = shift;
        if k == "f" {
            if !repeat {
                let w = &mut self.wld.walker;
                w.flying = !w.flying;
                w.grounded = false;
                let msg = if w.flying { "Flying (Space / E up, C down, F to walk)" } else { "Walking (F to fly)" };
                self.say(msg);
            }
        } else {
            self.wld.keys.insert(k.to_string());
        }
        true
    }

    pub(crate) fn on_key_up(&mut self, e: &KeyUpEvent) {
        // Letting go of Alt in a slide flips the constraint back (Alt is the hold-to-switch key).
        if self.modal.is_some() && self.slide_alt != e.keystroke.modifiers.alt {
            self.slide_alt = e.keystroke.modifiers.alt;
            self.modal_update();
        }
        if self.world() {
            self.wld.keys.remove(e.keystroke.key.as_str());
            self.wld.run = e.keystroke.modifiers.shift;
        }
    }

    /// Per-frame walking: input, gravity, collision, re-centring the window, camera.
    pub(crate) fn walk_tick(&mut self, dt: f32, window: &mut Window) {
        if !self.world() || self.edit || self.sculpt || self.modal.is_some() || self.wld.heights.is_empty() {
            return;
        }
        let held = |ks: &[&str]| ks.iter().any(|k| self.wld.keys.contains(*k));
        let axis = |plus: bool, minus: bool| plus as i32 as f32 - minus as i32 as f32;
        let (turn, pitch) = (axis(held(&["left"]), held(&["right"])), axis(held(&["down"]), held(&["up"])));
        let input = WalkInput {
            forward: axis(held(&["z", "w"]), held(&["s"])),
            right: axis(held(&["d"]), held(&["q", "a"])),
            up: axis(held(&["space", "e"]), held(&["c"])),
            jump: held(&["space"]),
            run: self.wld.run,
            yaw: self.view.yaw,
        };
        self.view.yaw += turn * LOOK_RATE * dt;
        self.view.pit = (self.view.pit + pitch * LOOK_RATE * dt).clamp(-1.45, 1.45);

        let WorldState { heights, walker, .. } = &mut self.wld;
        walker.step(dt, &input, &|x, y| surface_height(heights, x, y).unwrap_or(f32::INFINITY));

        // Far from the middle: slide the window (whole cells) so the player is back in the middle.
        let p = self.wld.walker.pos;
        if p.x.abs() > RECENTER || p.y.abs() > RECENTER {
            let (sx, sy) = ((p.x / WORLD_CELL).round() as i64, (p.y / WORLD_CELL).round() as i64);
            self.wld.origin[0] += sx;
            self.wld.origin[1] += sy;
            self.wld.walker.pos.x -= sx as f32 * WORLD_CELL;
            self.wld.walker.pos.y -= sy as f32 * WORLD_CELL;
            let (points, heights) = window_points(self.wld.origin);
            self.ed.mesh.pos = points.iter().map(|q| [q.x, q.y, q.z]).collect();
            self.wld.heights = heights;
        }
        self.sync_walk_view();

        let w = &self.wld.walker;
        if !self.wld.keys.is_empty() || !w.grounded || w.vel.length() > 0.05 {
            window.request_animation_frame();
        }
    }
}
