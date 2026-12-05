use std::f32::consts::PI;

pub(crate) type V3 = [f32; 3];
pub(crate) type R4 = [f32; 4];

pub(crate) const NR: f32 = 0.05;
pub(crate) const D2R: f32 = PI / 180.0;
pub(crate) const TABS: [&str; 5] = ["Layout", "Modeling", "Sculpting", "Shading", "Rendering"];
/// Which slot is which (README step 6: these three names are the only place that says so; the code
/// asks `SLOT_CUBE` for "the editable object" instead of writing 1).
pub(crate) const SLOT_CAMERA: usize = 0;
pub(crate) const SLOT_CUBE: usize = 1;
pub(crate) const SLOT_LIGHT: usize = 2;
pub(crate) const NAMES: [&str; 3] = ["Camera", "Sphere", "Light"];
pub(crate) const CAMP: V3 = [7.36, -6.93, 4.96];
pub(crate) const LITP: V3 = [4.08, 1.0, 5.9];
pub(crate) const LV: V3 = [-0.3, 0.6, 0.74];
pub(crate) const BRUSHES: [&str; 4] = ["Draw", "Clay Strips", "Grab", "Smooth"];
/// The tools of the left toolbar: (tool id the input code knows, name shown next to the icon).
/// Move / Rotate / Scale / Transform used to be here too, but they only selected; G / R / S do the work.
pub(crate) const TOOLS: [(usize, &str); 5] = [(0, "Select"), (1, "3D Cursor"), (6, "Annotate"), (7, "Measure"), (8, "Add Cube")];
/// The select tools that share ONE toolbar button (press and hold it, or click its corner mark, to pick one):
/// (tool id, name): 9 / 10 / 11 are Select Box / Circle / Lasso. Select Box is the default tool, and a plain click
/// with it selects like the old plain Select did (there is no separate Select tool any more).
pub(crate) const SEL_TOOLS: [(usize, &str); 3] = [(9, "Select Box"), (10, "Select Circle"), (11, "Select Lasso")];
/// The tool (and toolbar button choice) the app starts with.
pub(crate) const DEFAULT_SEL_TOOL: usize = 9;
pub(crate) fn is_sel_tool(t: usize) -> bool {
    SEL_TOOLS.iter().any(|s| s.0 == t)
}
/// Select Circle radius in UI units: (smallest, largest, default). The value lives in `Blender.pv["circle_r"]`.
pub(crate) const CIRCLE_R: (f32, f32, f32) = (3.0, 250.0, 25.0);
/// How long the select button has to be held before its tool list opens.
pub(crate) const HOLD_SECS: f32 = 0.35;
/// UI scale (every coordinate in the display list is multiplied by it when painted).
pub(crate) const UI_SCALE_DEFAULT: f32 = 1.3;
pub(crate) const UI_SCALE_MIN: f32 = 0.8;
pub(crate) const UI_SCALE_MAX: f32 = 2.5;

/// How close (UI units) a click has to be to pick a vertex / an edge in Edit Mode; the nearest one inside wins.
/// Holding Shift while dragging makes the mouse count this much (fine control, like Blender's precision mode).
pub(crate) const FINE_SCALE: f32 = 0.1;
pub(crate) const PICK_VERT_RADIUS: f32 = 20.0;
pub(crate) const PICK_EDGE_RADIUS: f32 = 16.0;

/// Most steps the undo timeline keeps.
pub(crate) const UNDO_LIMIT: usize = 64;

/// Deepest zoom of the viewport.
pub(crate) const ZOOM_MAX: f32 = 80.0;

// Level of detail of the CPU edit overlay on dense meshes (a 100 000 face cage after Apply / Del Lower or a
// lot of loop cuts). A wire that dense is a smear and cost one path tessellation per frame, so:
/// More visible edges than this: edges shorter than `DENSE_MIN_EDGE_PX` on screen are not drawn (picked ones always are).
pub(crate) const DENSE_EDGES: usize = 40_000;
pub(crate) const DENSE_MIN_EDGE_PX: f32 = 2.5;
/// Most edges the edit wire draws at once. Above `DENSE_EDGES` the longest ones on screen are kept (a stroked
/// path of more than this costs more per frame than the picture gains).
pub(crate) const MAX_DRAWN_EDGES: usize = 40_000;
/// More visible points than this in vertex mode: only picked points get a dot.
pub(crate) const DENSE_POINTS: usize = 30_000;
/// More drawn edges, or more points / face dots, than this: the edit wire and points are drawn into ONE cached image
/// (`overlay_cache.rs`, `forge_geometry::canvas`) instead of being sent to gpui as thousands of vector primitives
/// every frame. Fewer stay crisp vector paths.
pub(crate) const RASTER_ABOVE: usize = 4_000;
