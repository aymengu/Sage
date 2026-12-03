use std::f32::consts::PI;

pub(crate) type V3 = [f32; 3];
pub(crate) type R4 = [f32; 4];

pub(crate) const NR: f32 = 0.05;
pub(crate) const D2R: f32 = PI / 180.0;
pub(crate) const TABS: [&str; 5] = ["Layout", "Modeling", "Sculpting", "Shading", "Rendering"];
/// Which slot is which (README step 6: these three names are the only place that says so; the code
/// asks `SLOT_CUBE` for "the editable / Test world object" instead of writing 1).
pub(crate) const SLOT_CAMERA: usize = 0;
pub(crate) const SLOT_CUBE: usize = 1;
pub(crate) const SLOT_LIGHT: usize = 2;
pub(crate) const NAMES: [&str; 3] = ["Camera", "Cube", "Light"];
pub(crate) const CAMP: V3 = [7.36, -6.93, 4.96];
pub(crate) const LITP: V3 = [4.08, 1.0, 5.9];
pub(crate) const LV: V3 = [-0.3, 0.6, 0.74];
pub(crate) const BRUSHES: [&str; 4] = ["Draw", "Clay Strips", "Grab", "Smooth"];
/// The tools of the left toolbar: (tool id the input code knows, name shown next to the icon).
/// Move / Rotate / Scale / Transform used to be here too, but they only selected; G / R / S do the work.
pub(crate) const TOOLS: [(usize, &str); 5] = [(0, "Select"), (1, "3D Cursor"), (6, "Annotate"), (7, "Measure"), (8, "Add Cube")];
/// UI scale (every coordinate in the display list is multiplied by it when painted).
pub(crate) const UI_SCALE_DEFAULT: f32 = 1.3;
pub(crate) const UI_SCALE_MIN: f32 = 0.8;
pub(crate) const UI_SCALE_MAX: f32 = 2.5;

/// How close (UI units) a click has to be to pick a vertex / an edge in Edit Mode; the nearest one inside wins.
pub(crate) const PICK_VERT_RADIUS: f32 = 20.0;
pub(crate) const PICK_EDGE_RADIUS: f32 = 16.0;

/// Most steps the undo timeline keeps.
pub(crate) const UNDO_LIMIT: usize = 64;
pub(crate) const CV0: [V3; 8] = [
    [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
    [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
];
// All six faces wound counter-clockwise seen from outside (consistent outward normals); the patch
// cull's normal cone and the cage corner normals depend on it.
pub(crate) const CF: [[usize; 4]; 6] = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
